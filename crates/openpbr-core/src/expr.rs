//! Typed SSA procedural surface expression graph shared by Blender Shader Nodes,
//! MaterialX `nodegraph`s, and `Substansiate` layer compositors.

use crate::patterns::{BrickLayout, GaborOutput};
use crate::{AttributeBinding, TextureBinding};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Zero-based index identifying a node inside an [`ExprGraph`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ExprId(pub u32);

/// Built-in surface geometric quantities available inside shader expressions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GeometryInput {
    /// Primary UV0 coordinates `(u, v, 0)`.
    Uv0,
    /// Local/object-space surface position (`TexCoord.Object` / `Generated`).
    ObjectPosition,
    /// World-space surface position (`NewGeometry.Position`).
    WorldPosition,
    /// Unit world-space shading normal (`NewGeometry.Normal`).
    WorldNormal,
    /// Scalar projection of the surface normal onto world up (`dot(N, Up)`).
    UpComponent,
    /// `1.0` on back-facing fragments and `0.0` on front-facing fragments (`NewGeometry.Backfacing`).
    Backfacing,
    /// Statically baked mesh ambient occlusion factor `[0, 1]`.
    BakedAmbientOcclusion,
    /// World-space +U tangent of the mesh UV frame, in Blender's Z-up axes.
    WorldTangent,
    /// Stable-per-placement random value in `[0, 1]` (`Object Info.Random`).
    ObjectRandom,
}

/// Coordinate space of a [`ExprNode::SpaceTransform`] operand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CoordinateSpace {
    /// Blender's Z-up world.
    World,
    /// Z-up object space.
    Object,
    /// Cycles camera space: `+X` right, `+Y` up, `+Z` forward.
    Camera,
}

/// How a [`ExprNode::SpaceTransform`] operand responds to the transform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransformKind {
    /// Affected by rotation, scale and translation.
    Point,
    /// Affected by rotation and scale.
    Vector,
    /// Transformed by the inverse transpose and renormalized.
    Normal,
}

/// Scalar unary operations matching Blender `ShaderNodeMath` and MaterialX math nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ScalarUnaryOp {
    /// `|x|`
    Abs,
    /// Largest integer `<= x`.
    Floor,
    /// Smallest integer `>= x`.
    Ceil,
    /// Nearest integer (`floor(x + 0.5)`).
    Round,
    /// Truncation toward zero.
    Trunc,
    /// Fractional part `x - floor(x)`.
    Fract,
    /// Non-negative square root `sqrt(max(0, x))`.
    Sqrt,
    /// Reciprocal square root `1 / sqrt(x)` (`0` when `x <= 0`).
    InverseSqrt,
    /// Natural exponential `e^x`.
    Exp,
    /// Natural logarithm `ln(x)` (`0` when `x <= 0`).
    Ln,
    /// Sine (`radians`).
    Sin,
    /// Cosine (`radians`).
    Cos,
    /// Tangent (`radians`).
    Tan,
    /// Clamped arcsine `asin(clamp(x, -1, 1))`.
    Asin,
    /// Clamped arccosine `acos(clamp(x, -1, 1))`.
    Acos,
    /// Arctangent `atan(x)`.
    Atan,
    /// Hyperbolic sine.
    Sinh,
    /// Hyperbolic cosine.
    Cosh,
    /// Hyperbolic tangent.
    Tanh,
    /// Signum (`-1`, `0`, or `+1`).
    Sign,
    /// Degrees to radians.
    Radians,
    /// Radians to degrees.
    Degrees,
    /// Clamp to `[0, 1]`.
    Saturate,
    /// Arithmetic negation `-x`.
    Negate,
    /// Unit complement `1 - x`.
    Invert01,
}

/// Scalar binary operations matching Blender `ShaderNodeMath` and MaterialX math nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ScalarBinaryOp {
    /// `a + b`
    Add,
    /// `a - b`
    Subtract,
    /// `a * b`
    Multiply,
    /// Safe division (`0` when `|b| < 1e-12`).
    Divide,
    /// Power `a^b` (safe for non-positive bases).
    Power,
    /// Base-`b` logarithm `ln(a) / ln(b)`.
    Logarithm,
    /// `min(a, b)`
    Minimum,
    /// `max(a, b)`
    Maximum,
    /// Truncated remainder `a % b`.
    Modulo,
    /// Euclidean / floored modulo `rem_euclid(a, b)`.
    FlooredModulo,
    /// Grid snap `floor(a / b) * b`.
    Snap,
    /// Triangle ping-pong oscillation with period `2 * b`.
    PingPong,
    /// Two-argument arctangent `atan2(a, b)`.
    Atan2,
    /// `1.0` if `a > b` else `0.0`.
    GreaterThan,
    /// `1.0` if `a < b` else `0.0`.
    LessThan,
}

/// Scalar three-operand operations matching Blender `ShaderNodeMath` and `ShaderNodeClamp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ScalarTernaryOp {
    /// Fused multiply-add `a * b + c`.
    MultiplyAdd,
    /// `1.0` when `|a - b| <= max(c, 1e-5)`, else `0.0`.
    Compare,
    /// Polynomial smooth minimum of `a` and `b` with smoothing radius `c`.
    SmoothMin,
    /// Polynomial smooth maximum of `a` and `b` with smoothing radius `c`.
    SmoothMax,
    /// Periodic wrap of `a` into `[b, c)`.
    Wrap,
    /// Clamp `a` between `min(b, c)` and `max(b, c)` (`MINMAX`) or `[b, c]` (`RANGE`).
    ClampMinMax,
    /// Direct range clamp: if `b > c`, clamps to `[c, b]` only when `RANGE` is disabled; matches Blender `RANGE` clamp.
    ClampRange,
}

/// Three-component vector unary operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VecUnaryOp {
    /// Normalize to unit length (`(0, 0, 0)` when degenerate).
    Normalize,
    /// Component-wise floor.
    Floor,
    /// Component-wise ceiling.
    Ceil,
    /// Component-wise fractional part `v - floor(v)`.
    Fract,
    /// Component-wise absolute value.
    Abs,
    /// Component-wise negation.
    Negate,
    /// Component-wise sine.
    Sin,
    /// Component-wise cosine.
    Cos,
    /// Component-wise tangent.
    Tan,
    /// Round each component with ties toward positive infinity.
    Round,
    /// Component-wise sign, including zero.
    Sign,
}

/// Three-component vector binary operations returning a `Vec3`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VecBinaryOp {
    /// Component-wise addition.
    Add,
    /// Component-wise subtraction.
    Subtract,
    /// Component-wise multiplication.
    Multiply,
    /// Safe component-wise division.
    Divide,
    /// 3D cross product `lhs × rhs`.
    Cross,
    /// Projection of `lhs` onto `rhs`.
    Project,
    /// Reflection of `lhs` across unit normal `rhs`.
    Reflect,
    /// Component-wise minimum.
    Minimum,
    /// Component-wise maximum.
    Maximum,
    /// Component-wise grid snap to `rhs`.
    Snap,
    /// Component-wise truncated modulo.
    Modulo,
    /// Component-wise power, with zero for fractional powers of negative bases.
    Power,
}

/// Three-input vector operations. Refraction uses the first component of the third input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VecTernaryOp {
    /// Interpolate between the first two vectors with independent per-axis factors.
    Mix {
        /// Constrain each factor to the unit interval before interpolation.
        clamp_factor: bool,
    },
    /// Wrap each component into the range from the third input to the second.
    Wrap,
    /// Orient the first vector according to the dot product of the other two.
    Faceforward,
    /// Refract the incident vector across the normalized second vector.
    Refract,
}

/// Three-component vector binary operations returning a scalar `f32`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VecToScalarOp {
    /// Dot product `dot(lhs, rhs)`.
    Dot,
    /// Euclidean distance `|lhs - rhs|`.
    Distance,
    /// Vector magnitude `|lhs|` (`rhs` unused).
    Length,
}

/// Color space mode for `ShaderNodeCombineColor` and `ShaderNodeSeparateColor`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ColorSpaceMode {
    /// Linear RGB channels `(r, g, b)`.
    #[default]
    Rgb,
    /// Cylindrical HSV channels `(h, s, v)`.
    Hsv,
    /// Cylindrical HSL channels `(h, s, l)`.
    Hsl,
}

/// Color and scalar blend modes matching Blender `ShaderNodeMix` and `Substansiate`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ColorBlendMode {
    #[default]
    /// Linear interpolation `mix(a, b, factor)`.
    Mix,
    /// Multiplicative darkening `mix(a, a * b, factor)`.
    Multiply,
    /// Additive brightening `mix(a, a + b, factor)`.
    Add,
    /// Screen blend `mix(a, 1 - (1 - a)(1 - b), factor)`.
    Screen,
    /// Subtractive blend `mix(a, a - b, factor)`.
    Subtract,
    /// Overlay contrast blend.
    Overlay,
    /// Component-wise dark minimum `mix(a, min(a, b), factor)`.
    Darken,
    /// Component-wise light maximum `mix(a, max(a, b), factor)`.
    Lighten,
    /// Divide by the remaining intensity after applying the second color.
    Dodge,
    /// Inverse of Dodge applied to complementary colors.
    Burn,
    /// Combine screen and multiply for softer contrast.
    SoftLight,
    /// Add the second color centered on middle gray.
    LinearLight,
    /// Absolute difference between channels.
    Difference,
    /// Nonnegative, low-contrast difference blend.
    Exclusion,
    /// Divide channels, preserving the original when the divisor is zero.
    Divide,
    /// Transfer hue from a chromatic second color.
    Hue,
    /// Interpolate saturation when the first color is chromatic.
    Saturation,
    /// Transfer hue and saturation from a chromatic second color.
    Color,
    /// Interpolate HSV value.
    Value,
}

/// Transform mode for [`ExprNode::VectorMapping`] (`ShaderNodeMapping.vector_type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VectorMappingType {
    /// Transform point `R * (v * s) + loc`.
    Point,
    /// Inverse texture transform `(R^T * (v - loc)) / s`.
    Texture,
    /// Transform direction without translation `R * (v * s)`.
    Vector,
    /// Transform normal `normalize(R * (v / s))`.
    Normal,
}

/// Noise fractal family for [`ExprNode::BlenderNoise`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BlenderNoiseType {
    /// Standard fractional Brownian motion.
    Fbm,
    /// Multiplicative multifractal.
    Multifractal,
    /// Ridged multifractal.
    RidgedMultifractal,
    /// Hybrid additive/multiplicative multifractal.
    HybridMultifractal,
    /// Heterogeneous terrain.
    HeteroTerrain,
}

/// Bands axis direction for [`ExprNode::BlenderWave`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WaveBandsDir {
    /// Bands along X.
    X,
    /// Bands along Y.
    Y,
    /// Bands along Z.
    Z,
    /// Bands along X+Y+Z diagonal.
    Diagonal,
}

/// Rings axis direction for [`ExprNode::BlenderWave`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WaveRingsDir {
    /// Concentric around X axis.
    X,
    /// Concentric around Y axis.
    Y,
    /// Concentric around Z axis.
    Z,
    /// Spherical concentric around origin.
    Spherical,
}

/// Voronoi feature selector for [`ExprNode::BlenderVoronoi`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VoronoiFeature {
    /// Nearest cell center (`F1`).
    F1,
    /// Second-nearest cell center (`F2`).
    F2,
    /// Smoothly blended `F1`.
    SmoothF1,
    /// Distance to nearest Voronoi cell boundary.
    DistanceToEdge,
    /// Half distance between closest cell center and its nearest neighbor.
    NSphereRadius,
}

/// Distance metric for [`ExprNode::BlenderVoronoi`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VoronoiMetric {
    /// L2 Euclidean distance.
    Euclidean,
    /// L1 Manhattan distance.
    Manhattan,
    /// L-infinity Chebychev distance.
    Chebychev,
    /// Minkowski Lp distance with arbitrary exponent.
    Minkowski,
}

/// Output socket selector for [`ExprNode::BlenderVoronoi`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VoronoiOutput {
    /// Scalar distance (`x` broadcast).
    Distance,
    /// Per-cell random RGB color.
    Color,
    /// Cell feature site position (`xyz`, 0 for 1D).
    Position,
    /// 1D/4D feature W coordinate (`x` broadcast).
    W,
    /// Inscribed sphere radius (`x` broadcast).
    Radius,
}

/// Texture coordinate projection mode (`ShaderNodeTexImage` / `ShaderNodeTexEnvironment`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TexProjectionKind {
    /// Cylindrical tube mapping (`TexImage` `TUBE`).
    Tube,
    /// Spherical UV mapping (`TexImage` `SPHERE`).
    Sphere,
    /// Equirectangular panorama direction-to-UV (`TexEnvironment` `EQUIRECTANGULAR`).
    Equirectangular,
    /// Mirror ball direction-to-UV (`TexEnvironment` `MIRROR_BALL`).
    MirrorBall,
}

impl ColorBlendMode {
    /// Resolve a Blender Mix or Mix RGB `blend_type` identifier.
    pub fn from_blender_str(token: &str) -> Option<Self> {
        Some(match token {
            "MIX" => Self::Mix,
            "DARKEN" => Self::Darken,
            "MULTIPLY" => Self::Multiply,
            "BURN" => Self::Burn,
            "LIGHTEN" => Self::Lighten,
            "SCREEN" => Self::Screen,
            "DODGE" => Self::Dodge,
            "ADD" => Self::Add,
            "OVERLAY" => Self::Overlay,
            "SOFT_LIGHT" => Self::SoftLight,
            "LINEAR_LIGHT" => Self::LinearLight,
            "DIFFERENCE" => Self::Difference,
            "EXCLUSION" => Self::Exclusion,
            "SUBTRACT" => Self::Subtract,
            "DIVIDE" => Self::Divide,
            "HUE" => Self::Hue,
            "SATURATION" => Self::Saturation,
            "COLOR" => Self::Color,
            "VALUE" => Self::Value,
            _ => return None,
        })
    }
}

/// Interpolation curve for [`ExprNode::MapRange`] (`ShaderNodeMapRange`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum MapRangeInterp {
    /// Linear remapping.
    #[default]
    Linear,
    /// Quantized stepped remapping (`steps` intervals).
    Stepped,
    /// Cubic Hermite `3t^2 - 2t^3`.
    Smoothstep,
    /// Quintic Perlin `6t^5 - 15t^4 + 10t^3`.
    Smootherstep,
}

/// Interpolation mode for [`ExprNode::ColorRamp`] (`ShaderNodeValToRGB`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum RampInterp {
    /// Piecewise-constant step function.
    Constant,
    /// Piecewise-linear interpolation.
    #[default]
    Linear,
    /// Smooth cubic ease between adjacent stops.
    Ease,
}

/// Single color stop in a [`ExprNode::ColorRamp`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ColorRampStop {
    /// Normalized stop position in `[0, 1]`.
    pub position: f32,
    /// Linear RGB color at this stop.
    pub color: [f32; 3],
    /// Opacity alpha at this stop.
    pub alpha: f32,
}

/// Spatial pattern mode for [`ExprNode::Wave3d`] (`ShaderNodeTexWave`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum WaveKind {
    /// Planar wave bands.
    #[default]
    Bands,
    /// Concentric spherical/cylindrical rings.
    Rings,
}

/// Waveform shape for [`ExprNode::Wave3d`] (`ShaderNodeTexWave`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum WaveProfile {
    /// Sinusoidal wave `[0, 1]`.
    #[default]
    Sine,
    /// Sawtooth ramp `[0, 1]`.
    Saw,
    /// Symmetric triangle wave `[0, 1]`.
    Triangle,
}

/// Gradient falloff mode for [`ExprNode::Gradient3d`] (`ShaderNodeTexGradient`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum GradientKind {
    /// `clamp(x, 0, 1)`
    #[default]
    Linear,
    /// `clamp(x, 0, 1)^2`
    Quadratic,
    /// Cubic smoothstep along `x`.
    Easing,
    /// `clamp((x + y) * 0.5, 0, 1)`
    Diagonal,
    /// `max(1 - |p|, 0)`
    Spherical,
    /// `max(1 - |p|, 0)^2`
    QuadraticSphere,
    /// Normalized polar angle `atan2(y, x) / (2π) + 0.5`.
    Radial,
}

/// Vertex attribute holding Blender's Generated coordinates: the object-space position mapped
/// through the mesh's texture space, `(P - location) / (2 * size) + 0.5`.
pub const GENERATED_ATTRIBUTE: &str = "_bbn_generated";

/// Procedural surface expression node in topological SSA DAG order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ExprNode {
    /// Scalar floating-point constant.
    ConstFloat(f32),
    /// Three-component vector or linear RGB constant.
    ConstVec3([f32; 3]),
    /// Boolean constant.
    ConstBool(bool),
    /// Dynamic uniform parameter supplied by ECS simulation or material controls.
    Param {
        /// Canonical parameter name.
        name: String,
        /// Fallback value when unbound.
        default_value: f32,
    },
    /// Mesh or instance vertex attribute read.
    Attribute(AttributeBinding),
    /// 2D texture read.
    Texture(TextureBinding),
    /// Built-in surface geometric input.
    Geometry(GeometryInput),
    /// Scalar unary math operation.
    ScalarUnary {
        /// Unary operator.
        op: ScalarUnaryOp,
        /// Operand expression.
        input: ExprId,
        /// Clamp result to `[0, 1]`.
        clamp_01: bool,
    },
    /// Scalar binary math operation.
    ScalarBinary {
        /// Binary operator.
        op: ScalarBinaryOp,
        /// Left-hand operand.
        lhs: ExprId,
        /// Right-hand operand.
        rhs: ExprId,
        /// Clamp result to `[0, 1]`.
        clamp_01: bool,
    },
    /// Scalar three-operand math or clamp operation.
    ScalarTernary {
        /// Ternary operator.
        op: ScalarTernaryOp,
        /// First operand.
        a: ExprId,
        /// Second operand.
        b: ExprId,
        /// Third operand.
        c: ExprId,
        /// Clamp result to `[0, 1]`.
        clamp_01: bool,
    },
    /// Vector unary operation.
    VecUnary {
        /// Unary vector operator.
        op: VecUnaryOp,
        /// Input vector expression.
        input: ExprId,
    },
    /// Vector binary operation returning a `Vec3`.
    VecBinary {
        /// Binary vector operator.
        op: VecBinaryOp,
        /// Left-hand vector.
        lhs: ExprId,
        /// Right-hand vector.
        rhs: ExprId,
    },
    /// Three-input vector operation.
    VecTernary {
        /// Operation to evaluate.
        op: VecTernaryOp,
        /// First vector.
        a: ExprId,
        /// Second vector.
        b: ExprId,
        /// Third vector or refraction ratio.
        c: ExprId,
    },
    /// Multiplies a vector by a scalar factor (`ShaderNodeVectorMath::SCALE`).
    VecScale {
        /// Input vector.
        vec: ExprId,
        /// Scalar multiplier.
        scale: ExprId,
    },
    /// Vector operation reducing to a scalar (`Dot`, `Distance`, `Length`).
    VecToScalar {
        /// Reduction operator.
        op: VecToScalarOp,
        /// Primary vector.
        lhs: ExprId,
        /// Secondary vector (unused for `Length`).
        rhs: ExprId,
    },
    /// Cubic Hermite `smoothstep(edge0, edge1, x)`.
    Smoothstep {
        /// Lower edge.
        edge0: ExprId,
        /// Upper edge.
        edge1: ExprId,
        /// Input scalar.
        x: ExprId,
    },
    /// Scalar range remapping (`ShaderNodeMapRange`).
    MapRange {
        /// Input scalar value.
        value: ExprId,
        /// Source minimum.
        from_min: ExprId,
        /// Source maximum.
        from_max: ExprId,
        /// Target minimum.
        to_min: ExprId,
        /// Target maximum.
        to_max: ExprId,
        /// Step count when `interp == MapRangeInterp::Stepped`.
        steps: ExprId,
        /// Interpolation mode.
        interp: MapRangeInterp,
        /// Clamp output between `to_min` and `to_max`.
        clamp: bool,
    },
    /// Multi-stop color ramp (`ShaderNodeValToRGB`).
    ColorRamp {
        /// Normalized lookup factor `[0, 1]`.
        factor: ExprId,
        /// Sorted color stops.
        stops: Vec<ColorRampStop>,
        /// Stop interpolation mode.
        interp: RampInterp,
    },
    /// Single-channel curve lookup (`ShaderNodeFloatCurve`).
    FloatCurve {
        /// Blend factor `[0, 1]` between original `value` and curve-mapped value.
        factor: ExprId,
        /// Input scalar `x`.
        value: ExprId,
        /// Sorted `[x, y]` control points.
        points: Vec<[f32; 2]>,
        /// Blender-sampled curve for exports that preserve handle interpolation.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        table: Option<crate::curve::CurveTable>,
    },
    /// HSV color adjustment (`ShaderNodeHueSaturation`).
    HueSaturationValue {
        /// Hue shift (`0.5` = no shift).
        hue: ExprId,
        /// Saturation multiplier (`1.0` = unchanged).
        saturation: ExprId,
        /// Value multiplier (`1.0` = unchanged).
        value: ExprId,
        /// Mix factor `[0, 1]`.
        factor: ExprId,
        /// Input RGB color.
        color: ExprId,
    },
    /// Brightness and contrast adjustment (`ShaderNodeBrightContrast`).
    BrightContrast {
        /// Input RGB color.
        color: ExprId,
        /// Additive brightness offset.
        bright: ExprId,
        /// Contrast slope delta around `0.5`.
        contrast: ExprId,
    },
    /// Per-channel power gamma (`ShaderNodeGamma`).
    Gamma {
        /// Input RGB color.
        color: ExprId,
        /// Gamma exponent.
        gamma: ExprId,
    },
    /// Dielectric Fresnel reflectance factor from index of refraction (`ShaderNodeFresnel`).
    Fresnel {
        /// Dielectric IOR.
        ior: ExprId,
    },
    /// Dielectric Fresnel reflectance from `ShaderNodeLayerWeight.Fresnel`.
    LayerWeightFresnel {
        /// Weight blend parameter in `[0, 1)`.
        blend: ExprId,
    },
    /// Grazing facing factor (`ShaderNodeLayerWeight` `Facing`).
    LayerWeightFacing {
        /// Blend exponent parameter `[0, 1)`.
        blend: ExprId,
    },
    /// Normalized local bounding-box surface coordinates (`ShaderNodeTexCoord.Generated`).
    /// Generated shaders read them from the [`GENERATED_ATTRIBUTE`] vertex attribute.
    GeneratedPosition,
    /// Incoming view reflection vector around the world shading normal (`ShaderNodeTexCoord.Reflection`).
    TexCoordReflection,
    /// Viewport NDC window coordinates (`ShaderNodeTexCoord.Window`).
    TexCoordWindow,
    /// Combines three channels from RGB/HSV/HSL into linear RGB (`ShaderNodeCombineColor`).
    CombineColor {
        /// Input color space.
        mode: ColorSpaceMode,
        /// First channel (`R` or `Hue`).
        a: ExprId,
        /// Second channel (`G` or `Saturation`).
        b: ExprId,
        /// Third channel (`B`, `Value`, or `Lightness`).
        c: ExprId,
    },
    /// Extracts a single channel in RGB/HSV/HSL from linear RGB (`ShaderNodeSeparateColor`).
    SeparateColor {
        /// Target color space.
        mode: ColorSpaceMode,
        /// Input linear RGB color.
        color: ExprId,
        /// Channel index (`0..=2`).
        channel: u8,
    },
    /// Affine coordinate transform (`ShaderNodeMapping`).
    UvMapping {
        /// Input 3D/UV coordinate vector.
        vector: ExprId,
        /// Translation `[tx, ty, tz]`.
        location: [f32; 3],
        /// Extrinsic XYZ Euler rotation in radians `[rx, ry, rz]`.
        rotation: [f32; 3],
        /// Scale `[sx, sy, sz]`.
        scale: [f32; 3],
    },
    /// Scalar blend operation.
    MixScalar {
        /// Blend weight `[0, 1]`.
        factor: ExprId,
        /// First scalar.
        a: ExprId,
        /// Second scalar.
        b: ExprId,
        /// Blend operator.
        mode: ColorBlendMode,
        /// Clamp result to `[0, 1]`.
        clamp_01: bool,
    },
    /// Three-channel RGB/vector blend operation.
    MixVec3 {
        /// Blend weight.
        factor: ExprId,
        /// Allow extrapolation for Blender Mix with Clamp Factor disabled.
        #[serde(default)]
        unclamped_factor: bool,
        /// First color/vector.
        a: ExprId,
        /// Second color/vector.
        b: ExprId,
        /// Blend operator.
        mode: ColorBlendMode,
        /// Clamp result to `[0, 1]^3`.
        clamp_01: bool,
    },
    /// Packs three scalars into `(x, y, z)`.
    CombineVec3 {
        /// X channel.
        x: ExprId,
        /// Y channel.
        y: ExprId,
        /// Z channel.
        z: ExprId,
    },
    /// Extracts component `index` (`0 = x`, `1 = y`, `2 = z`) from `vec`.
    ExtractComponent {
        /// Source vector.
        vec: ExprId,
        /// Component index `0..=2`.
        index: u8,
    },
    /// Broadcasts a scalar across `(s, s, s)`.
    SplatVec3(ExprId),
    /// Reoriented Normal Mapping `rnm(base, detail)`.
    ReorientedNormal {
        /// Base tangent-space normal.
        base: ExprId,
        /// Detail tangent-space normal.
        detail: ExprId,
    },
    /// Hemisphere-consistent anisotropy tangent blend `axis_mix(a, b, factor)`.
    AxisMix {
        /// First tangent direction.
        a: ExprId,
        /// Second tangent direction.
        b: ExprId,
        /// Interpolation weight `[0, 1]`.
        factor: ExprId,
    },
    /// Decodes a Blender tangent-space Normal Map and returns a world-space normal.
    TangentNormalMap {
        /// Encoded RGB vector in [0, 1].
        color: ExprId,
        /// Scale of the decoded tangent-space X and Y before normalizing.
        strength: ExprId,
    },
    /// Perturbs a normal from a scalar height field (`ShaderNodeBump`).
    BumpNormal {
        /// Base normal expression.
        base_normal: ExprId,
        /// Scalar height expression.
        height: ExprId,
        /// Blend strength `[0, 1]`.
        strength: ExprId,
        /// World-space bump distance scale in meters.
        distance: ExprId,
        /// Invert height gradient sign.
        invert: bool,
    },
    /// Multi-octave 3D fBm Perlin noise (`ShaderNodeTexNoise`).
    Noise3d {
        /// Sample coordinate vector.
        vector: ExprId,
        /// Frequency scale.
        scale: ExprId,
        /// Detail octave count `[0, 15]`.
        detail: ExprId,
        /// Octave amplitude persistence `[0, 1]`.
        roughness: ExprId,
        /// Octave frequency multiplier.
        lacunarity: ExprId,
        /// Emit decorrelated 3-channel RGB noise when `true`, or scalar `Fac` when `false`.
        color_output: bool,
    },
    /// 3D Euclidean F1 cellular Voronoi distance (`ShaderNodeTexVoronoi`).
    Voronoi3dF1 {
        /// Sample coordinate vector.
        vector: ExprId,
        /// Cell frequency scale.
        scale: ExprId,
        /// Jitter randomness `[0, 1]`.
        randomness: ExprId,
    },
    /// 3D procedural wave bands/rings (`ShaderNodeTexWave`).
    Wave3d {
        /// Sample coordinate vector.
        vector: ExprId,
        /// Wave frequency scale.
        scale: ExprId,
        /// Perlin distortion amount.
        distortion: ExprId,
        /// Distortion fBm detail octaves.
        detail: ExprId,
        /// Bands vs rings geometry.
        kind: WaveKind,
        /// Sine, saw, or triangle waveform.
        profile: WaveProfile,
    },
    /// 3D procedural coordinate gradient (`ShaderNodeTexGradient`).
    Gradient3d {
        /// Sample coordinate vector.
        vector: ExprId,
        /// Falloff profile.
        kind: GradientKind,
    },
    /// 3D procedural checker pattern (`ShaderNodeTexChecker`).
    Checker3d {
        /// Sample coordinate vector.
        vector: ExprId,
        /// Even-cell color.
        color1: ExprId,
        /// Odd-cell color.
        color2: ExprId,
        /// Cell frequency scale.
        scale: ExprId,
    },
    /// Analytic 2D UV0 checkerboard (`MaterialX stdlib checkerboard`).
    Checkerboard2d {
        /// Even-cell color.
        color1: ExprId,
        /// Odd-cell color.
        color2: ExprId,
        /// UV tiling counts `[tu, tv]`.
        uv_tiling: [f32; 2],
        /// UV phase offset `[ou, ov]`.
        uv_offset: [f32; 2],
    },
    /// General Cycles `ShaderNodeMapping` transform with dynamic inputs and `vector_type`.
    VectorMapping {
        /// Input coordinate vector.
        vector: ExprId,
        /// Translation vector.
        location: ExprId,
        /// Extrinsic XYZ Euler rotation vector (radians).
        rotation: ExprId,
        /// Non-uniform scale vector.
        scale: ExprId,
        /// Transform mode.
        kind: VectorMappingType,
    },
    /// Cycles-exact `ShaderNodeTexNoise` (1D-4D, Jenkins hash, all 5 fractal modes).
    BlenderNoise {
        /// Input vector coordinate.
        vector: ExprId,
        /// Input 1D/4D `W` coordinate.
        w: ExprId,
        /// Frequency scale.
        scale: ExprId,
        /// Fractal detail `[0, 15]`.
        detail: ExprId,
        /// Octave roughness `>= 0`.
        roughness: ExprId,
        /// Octave frequency multiplier.
        lacunarity: ExprId,
        /// Terrain fractal offset.
        offset: ExprId,
        /// Terrain fractal gain.
        gain: ExprId,
        /// Domain warp distortion amount.
        distortion: ExprId,
        /// Dimensions (`1`, `2`, `3`, or `4`).
        dimensions: u8,
        /// Noise fractal type.
        noise_type: BlenderNoiseType,
        /// Normalize fBm output to `[0, 1]`.
        normalize: bool,
        /// Output RGB vector instead of scalar `Fac`.
        output_color: bool,
    },
    /// Cycles-exact `ShaderNodeTexWave` (bands/rings directions, detail scale/roughness, phase offset).
    BlenderWave {
        /// Input coordinate vector.
        vector: ExprId,
        /// Frequency scale.
        scale: ExprId,
        /// Distortion amplitude.
        distortion: ExprId,
        /// Distortion noise detail.
        detail: ExprId,
        /// Distortion noise frequency scale.
        detail_scale: ExprId,
        /// Distortion noise roughness.
        detail_roughness: ExprId,
        /// Wave phase offset in radians.
        phase_offset: ExprId,
        /// Bands vs rings wave kind.
        kind: WaveKind,
        /// Bands axis direction.
        bands_dir: WaveBandsDir,
        /// Rings axis direction.
        rings_dir: WaveRingsDir,
        /// Wave waveform profile.
        profile: WaveProfile,
    },
    /// Cycles-exact `ShaderNodeTexVoronoi` (1D-4D, all features/metrics/outputs, fractal & normalize).
    BlenderVoronoi {
        /// Input coordinate vector.
        vector: ExprId,
        /// Input 1D/4D `W` coordinate.
        w: ExprId,
        /// Feature grid frequency scale.
        scale: ExprId,
        /// Fractal octaves `[0, 15]`.
        detail: ExprId,
        /// Fractal roughness `[0, 1]`.
        roughness: ExprId,
        /// Fractal lacunarity.
        lacunarity: ExprId,
        /// Smooth F1 blend smoothness.
        smoothness: ExprId,
        /// Minkowski distance exponent.
        exponent: ExprId,
        /// Cell jitter `[0, 1]`.
        randomness: ExprId,
        /// Dimensions (`1`, `2`, `3`, or `4`).
        dimensions: u8,
        /// Feature selector.
        feature: VoronoiFeature,
        /// Distance metric.
        metric: VoronoiMetric,
        /// Normalize distance/color to `[0, 1]`.
        normalize: bool,
        /// Selected output socket.
        output: VoronoiOutput,
    },
    /// `ShaderNodeVectorTransform` between world, object and camera space.
    SpaceTransform {
        /// Vector operand.
        vector: ExprId,
        /// Space the operand is in.
        from: CoordinateSpace,
        /// Space of the result.
        to: CoordinateSpace,
        /// Point, direction or normal.
        kind: TransformKind,
    },
    /// `ShaderNodeBlackbody` color for a temperature in kelvin.
    Blackbody {
        /// Temperature operand.
        temperature: ExprId,
    },
    /// Projects a 3D/direction coordinate into 2D UV `[u, v, 0.0]`.
    TexProjection {
        /// Input 3D coordinate or direction vector.
        coord: ExprId,
        /// Projection mapping kind.
        kind: TexProjectionKind,
    },
    /// Cycles-exact `ShaderNodeTexWhiteNoise`.
    WhiteNoise {
        /// Input vector (`2D` to `4D`).
        vector: ExprId,
        /// Input `W` coordinate (`1D` and `4D`).
        w: ExprId,
        /// Dimensions (`1`, `2`, `3`, or `4`).
        dimensions: u8,
        /// Output `Color` instead of `Value`.
        output_color: bool,
    },
    /// Cycles-exact `ShaderNodeTexMagic`.
    Magic {
        /// Input coordinate vector.
        vector: ExprId,
        /// Coordinate multiplier.
        scale: ExprId,
        /// Distortion amount.
        distortion: ExprId,
        /// Turbulence depth.
        depth: u8,
        /// Output `Color` instead of `Fac`.
        output_color: bool,
    },
    /// Cycles-exact `ShaderNodeTexBrick`.
    Brick {
        /// Input coordinate vector.
        vector: ExprId,
        /// First brick color.
        color1: ExprId,
        /// Second brick color.
        color2: ExprId,
        /// Mortar color.
        mortar: ExprId,
        /// Coordinate multiplier.
        scale: ExprId,
        /// Mortar half width.
        mortar_size: ExprId,
        /// Mortar transition width.
        mortar_smooth: ExprId,
        /// Per-brick color bias.
        bias: ExprId,
        /// Brick width.
        brick_width: ExprId,
        /// Row height.
        row_height: ExprId,
        /// Row offset and squash settings.
        layout: BrickLayout,
        /// Output `Fac` instead of `Color`.
        output_fac: bool,
    },
    /// Cycles-exact `ShaderNodeTexGabor`.
    Gabor {
        /// Input coordinate vector.
        vector: ExprId,
        /// Coordinate multiplier.
        scale: ExprId,
        /// Kernel frequency.
        frequency: ExprId,
        /// Anisotropy `[0, 1]`.
        anisotropy: ExprId,
        /// 3D direction, or the 2D angle in `x`.
        orientation: ExprId,
        /// `3D` variant instead of `2D`.
        three_d: bool,
        /// Selected output socket.
        output: GaborOutput,
    },
    /// `ShaderNodeTexImage` sampled at a computed coordinate, like Cycles' `svm_node_tex_image`.
    /// [`ExprNode::Texture`] samples at the mesh UV instead.
    ImageTexture {
        /// Image slot, encoding, wrap mode and the channel read (UV scale and offset unused).
        tex: TextureBinding,
        /// Texture coordinate; `x` and `y` are Blender UV, with `v` up.
        uv: ExprId,
        /// `Closest` interpolation instead of `Linear`.
        closest: bool,
    },
    /// `ShaderNodeTexImage` with `Box` projection: three axis-facing samples blended by the
    /// object-space normal, like Cycles' `svm_node_tex_image_box`.
    ImageBox {
        /// Image slot, encoding, wrap mode and the channel read (UV scale and offset unused).
        tex: TextureBinding,
        /// Texture coordinate, projected along X, Y and Z.
        position: ExprId,
        /// Object-space normal that weights the projections.
        normal: ExprId,
        /// `projection_blend` in `[0, 1]`.
        blend: f32,
        /// `Closest` interpolation instead of `Linear`.
        closest: bool,
    },
}

/// Dependency footprint of an [`ExprGraph`] subgraph, used by compilers to classify
/// expressions into `CompileTime` (foldable or UV-bakeable), `GpuVertex`, or `GpuFragment`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExprDependencies {
    /// Dynamic runtime parameters read by the subgraph.
    pub params: BTreeSet<String>,
    /// Mesh or instance attributes read by the subgraph.
    pub attributes: BTreeSet<String>,
    /// 2D texture slots sampled by the subgraph.
    pub textures: BTreeSet<String>,
    /// Whether the subgraph reads non-UV 3D geometry, normals, view angle, or baked AO.
    pub uses_spatial_or_view_geometry: bool,
    /// Reads the fragment tangent frame or requires screen-space height derivatives.
    pub uses_fragment_normal: bool,
    /// Whether the subgraph reads primary `Uv0` coordinates.
    pub uses_uv: bool,
    /// Number of procedural noise/math expression nodes in the subgraph.
    pub node_count: usize,
}

impl ExprDependencies {
    /// Returns `true` when the expression depends strictly on constants, `Uv0`, and static textures,
    /// meaning it can be constant-folded or rasterized into a baked 2D texture at compile time.
    pub fn is_compile_time_bakeable(&self) -> bool {
        self.params.is_empty() && self.attributes.is_empty() && !self.uses_spatial_or_view_geometry
    }

    /// Returns `true` when the expression is a pure compile-time constant independent of UVs and textures.
    pub fn is_constant(&self) -> bool {
        self.is_compile_time_bakeable() && self.textures.is_empty() && !self.uses_uv
    }
}

/// Arena storing typed procedural surface expressions in topological SSA order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ExprGraph {
    /// Ordered list of expression nodes indexed by [`ExprId`].
    pub nodes: Vec<ExprNode>,
}

impl ExprGraph {
    /// Creates an empty expression graph.
    pub fn new() -> Self {
        Self { nodes: Vec::new() }
    }

    /// Appends `node` to the arena and returns its [`ExprId`].
    pub fn push(&mut self, node: ExprNode) -> ExprId {
        let id = ExprId(self.nodes.len() as u32);
        self.nodes.push(node);
        id
    }

    /// Borrows the [`ExprNode`] at `id`, if within bounds.
    pub fn get(&self, id: ExprId) -> Option<&ExprNode> {
        self.nodes.get(id.0 as usize)
    }

    /// Pushes a scalar floating-point literal.
    pub fn const_f32(&mut self, v: f32) -> ExprId {
        self.push(ExprNode::ConstFloat(v))
    }

    /// Pushes a 3-component vector or linear RGB literal.
    pub fn const_vec3(&mut self, v: [f32; 3]) -> ExprId {
        self.push(ExprNode::ConstVec3(v))
    }

    /// Interns a named dynamic uniform parameter, deduplicating repeated references to `name`.
    pub fn param(&mut self, name: impl Into<String>, default_value: f32) -> ExprId {
        let name = name.into();
        for (idx, existing) in self.nodes.iter().enumerate() {
            if let ExprNode::Param {
                name: existing_name,
                ..
            } = existing
                && existing_name == &name
            {
                return ExprId(idx as u32);
            }
        }
        self.push(ExprNode::Param {
            name,
            default_value,
        })
    }

    /// Appends a unary scalar operation, constant-folding immediately when `input` is constant.
    pub fn unary(&mut self, op: ScalarUnaryOp, input: ExprId, clamp_01: bool) -> ExprId {
        if let Some(&ExprNode::ConstFloat(x)) = self.get(input) {
            let mut v = eval_scalar_unary(op, x);
            if clamp_01 {
                v = v.clamp(0.0, 1.0);
            }
            return self.const_f32(v);
        }
        self.push(ExprNode::ScalarUnary {
            op,
            input,
            clamp_01,
        })
    }

    /// Appends a binary scalar operation, constant-folding immediately when both operands are constant.
    pub fn binary(
        &mut self,
        op: ScalarBinaryOp,
        lhs: ExprId,
        rhs: ExprId,
        clamp_01: bool,
    ) -> ExprId {
        if let (Some(&ExprNode::ConstFloat(a)), Some(&ExprNode::ConstFloat(b))) =
            (self.get(lhs), self.get(rhs))
        {
            let mut v = eval_scalar_binary(op, a, b);
            if clamp_01 {
                v = v.clamp(0.0, 1.0);
            }
            return self.const_f32(v);
        }
        self.push(ExprNode::ScalarBinary {
            op,
            lhs,
            rhs,
            clamp_01,
        })
    }

    /// Appends a ternary scalar operation, constant-folding immediately when all three operands are constant.
    pub fn ternary(
        &mut self,
        op: ScalarTernaryOp,
        a: ExprId,
        b: ExprId,
        c: ExprId,
        clamp_01: bool,
    ) -> ExprId {
        if let (
            Some(&ExprNode::ConstFloat(va)),
            Some(&ExprNode::ConstFloat(vb)),
            Some(&ExprNode::ConstFloat(vc)),
        ) = (self.get(a), self.get(b), self.get(c))
        {
            let mut v = eval_scalar_ternary(op, va, vb, vc);
            if clamp_01 {
                v = v.clamp(0.0, 1.0);
            }
            return self.const_f32(v);
        }
        self.push(ExprNode::ScalarTernary {
            op,
            a,
            b,
            c,
            clamp_01,
        })
    }

    /// Appends a `Vec3` blend node, constant-folding immediately when `factor`, `a`, and `b` are constant.
    pub fn mix_vec3(
        &mut self,
        factor: ExprId,
        a: ExprId,
        b: ExprId,
        mode: ColorBlendMode,
        clamp_01: bool,
    ) -> ExprId {
        if let (
            Some(&ExprNode::ConstFloat(t)),
            Some(&ExprNode::ConstVec3(va)),
            Some(&ExprNode::ConstVec3(vb)),
        ) = (self.get(factor), self.get(a), self.get(b))
        {
            let out = crate::math::blend_vec3(t, va, vb, mode, clamp_01);
            return self.const_vec3(out);
        }
        self.push(ExprNode::MixVec3 {
            factor,
            unclamped_factor: false,
            a,
            b,
            mode,
            clamp_01,
        })
    }

    /// Recursively collects all parameters, attributes, textures, and geometric inputs
    /// transitively referenced by `root`.
    pub fn dependencies(&self, root: ExprId) -> ExprDependencies {
        let mut deps = ExprDependencies::default();
        let mut visited = BTreeSet::new();
        self.collect_deps(root, &mut deps, &mut visited);
        deps.node_count = visited.len();
        deps
    }

    fn collect_deps(
        &self,
        id: ExprId,
        deps: &mut ExprDependencies,
        visited: &mut BTreeSet<ExprId>,
    ) {
        if !visited.insert(id) {
            return;
        }
        let Some(node) = self.get(id) else {
            return;
        };
        match node {
            ExprNode::ConstFloat(_) | ExprNode::ConstVec3(_) | ExprNode::ConstBool(_) => {}
            ExprNode::Param { name, .. } => {
                deps.params.insert(name.clone());
            }
            ExprNode::Attribute(attr) => {
                deps.attributes.insert(attr.name.clone());
            }
            ExprNode::Texture(tex) => {
                deps.textures.insert(tex.slot_name.clone());
                deps.uses_uv = true;
            }
            ExprNode::ImageTexture { tex, uv, .. } => {
                deps.textures.insert(tex.slot_name.clone());
                self.collect_deps(*uv, deps, visited);
            }
            ExprNode::ImageBox {
                tex,
                position,
                normal,
                ..
            } => {
                deps.textures.insert(tex.slot_name.clone());
                self.collect_deps(*position, deps, visited);
                self.collect_deps(*normal, deps, visited);
            }
            ExprNode::Geometry(g) => match g {
                GeometryInput::Uv0 => deps.uses_uv = true,
                GeometryInput::ObjectPosition
                | GeometryInput::WorldPosition
                | GeometryInput::WorldNormal
                | GeometryInput::UpComponent
                | GeometryInput::Backfacing
                | GeometryInput::BakedAmbientOcclusion
                | GeometryInput::WorldTangent
                | GeometryInput::ObjectRandom => {
                    deps.uses_spatial_or_view_geometry = true;
                }
            },
            ExprNode::Fresnel { ior } => {
                deps.uses_spatial_or_view_geometry = true;
                self.collect_deps(*ior, deps, visited);
            }
            ExprNode::LayerWeightFresnel { blend } | ExprNode::LayerWeightFacing { blend } => {
                deps.uses_spatial_or_view_geometry = true;
                self.collect_deps(*blend, deps, visited);
            }
            ExprNode::SpaceTransform { vector, .. } => {
                deps.uses_spatial_or_view_geometry = true;
                self.collect_deps(*vector, deps, visited);
            }
            ExprNode::GeneratedPosition
            | ExprNode::TexCoordReflection
            | ExprNode::TexCoordWindow => {
                deps.uses_spatial_or_view_geometry = true;
            }
            ExprNode::BumpNormal { .. } | ExprNode::TangentNormalMap { .. } => {
                deps.uses_fragment_normal = true;
                deps.uses_spatial_or_view_geometry = true;
                for child in node.child_ids() {
                    self.collect_deps(child, deps, visited);
                }
            }
            ExprNode::Checkerboard2d { color1, color2, .. } => {
                deps.uses_uv = true;
                self.collect_deps(*color1, deps, visited);
                self.collect_deps(*color2, deps, visited);
            }
            other => {
                for child in other.child_ids() {
                    self.collect_deps(child, deps, visited);
                }
            }
        }
    }
}

impl ExprNode {
    /// Returns the immediate operand [`ExprId`]s referenced by this node.
    pub fn child_ids(&self) -> Vec<ExprId> {
        match self {
            Self::ConstFloat(_)
            | Self::ConstVec3(_)
            | Self::ConstBool(_)
            | Self::Param { .. }
            | Self::Attribute(_)
            | Self::Texture(_)
            | Self::Geometry(_)
            | Self::GeneratedPosition
            | Self::TexCoordReflection
            | Self::TexCoordWindow => Vec::new(),
            Self::ScalarUnary { input, .. }
            | Self::VecUnary { input, .. }
            | Self::SplatVec3(input)
            | Self::Fresnel { ior: input }
            | Self::LayerWeightFresnel { blend: input }
            | Self::LayerWeightFacing { blend: input }
            | Self::UvMapping { vector: input, .. }
            | Self::ColorRamp { factor: input, .. }
            | Self::Gradient3d { vector: input, .. }
            | Self::SeparateColor { color: input, .. }
            | Self::TexProjection { coord: input, .. }
            | Self::ImageTexture { uv: input, .. }
            | Self::Blackbody { temperature: input }
            | Self::SpaceTransform { vector: input, .. }
            | Self::ExtractComponent { vec: input, .. } => vec![*input],
            Self::ScalarBinary { lhs, rhs, .. }
            | Self::VecBinary { lhs, rhs, .. }
            | Self::VecScale {
                vec: lhs,
                scale: rhs,
            }
            | Self::VecToScalar { lhs, rhs, .. }
            | Self::ImageBox {
                position: lhs,
                normal: rhs,
                ..
            }
            | Self::TangentNormalMap {
                color: lhs,
                strength: rhs,
            }
            | Self::ReorientedNormal {
                base: lhs,
                detail: rhs,
            }
            | Self::FloatCurve {
                factor: lhs,
                value: rhs,
                ..
            }
            | Self::Gamma {
                color: lhs,
                gamma: rhs,
            }
            | Self::Checkerboard2d {
                color1: lhs,
                color2: rhs,
                ..
            } => vec![*lhs, *rhs],
            other => other.multi_child_ids(),
        }
    }

    fn multi_child_ids(&self) -> Vec<ExprId> {
        match self {
            Self::ScalarTernary { a, b, c, .. }
            | Self::VecTernary { a, b, c, .. }
            | Self::Smoothstep {
                edge0: a,
                edge1: b,
                x: c,
            }
            | Self::MixScalar {
                factor: a,
                a: b,
                b: c,
                ..
            }
            | Self::MixVec3 {
                factor: a,
                a: b,
                b: c,
                ..
            }
            | Self::CombineVec3 { x: a, y: b, z: c }
            | Self::CombineColor { a, b, c, .. }
            | Self::AxisMix { a, b, factor: c }
            | Self::BrightContrast {
                color: a,
                bright: b,
                contrast: c,
            }
            | Self::Voronoi3dF1 {
                vector: a,
                scale: b,
                randomness: c,
            } => vec![*a, *b, *c],
            Self::BumpNormal {
                base_normal,
                height,
                strength,
                distance,
                ..
            } => vec![*base_normal, *height, *strength, *distance],
            Self::Wave3d {
                vector,
                scale,
                distortion,
                detail,
                ..
            }
            | Self::Checker3d {
                vector,
                color1: scale,
                color2: distortion,
                scale: detail,
            } => vec![*vector, *scale, *distortion, *detail],
            Self::HueSaturationValue {
                hue,
                saturation,
                value,
                factor,
                color,
            }
            | Self::Noise3d {
                vector: hue,
                scale: saturation,
                detail: value,
                roughness: factor,
                lacunarity: color,
                ..
            } => vec![*hue, *saturation, *value, *factor, *color],
            Self::MapRange {
                value,
                from_min,
                from_max,
                to_min,
                to_max,
                steps,
                ..
            } => vec![*value, *from_min, *from_max, *to_min, *to_max, *steps],
            other => other.blender_child_ids(),
        }
    }

    fn blender_child_ids(&self) -> Vec<ExprId> {
        match self {
            Self::VectorMapping {
                vector,
                location,
                rotation,
                scale,
                ..
            } => vec![*vector, *location, *rotation, *scale],
            Self::BlenderWave {
                vector,
                scale,
                distortion,
                detail,
                detail_scale,
                detail_roughness,
                phase_offset,
                ..
            } => vec![
                *vector,
                *scale,
                *distortion,
                *detail,
                *detail_scale,
                *detail_roughness,
                *phase_offset,
            ],
            Self::BlenderNoise {
                vector,
                w,
                scale,
                detail,
                roughness,
                lacunarity,
                offset,
                gain,
                distortion,
                ..
            } => vec![
                *vector,
                *w,
                *scale,
                *detail,
                *roughness,
                *lacunarity,
                *offset,
                *gain,
                *distortion,
            ],
            Self::BlenderVoronoi {
                vector,
                w,
                scale,
                detail,
                roughness,
                lacunarity,
                smoothness,
                exponent,
                randomness,
                ..
            } => vec![
                *vector,
                *w,
                *scale,
                *detail,
                *roughness,
                *lacunarity,
                *smoothness,
                *exponent,
                *randomness,
            ],
            other => other.pattern_child_ids(),
        }
    }

    fn pattern_child_ids(&self) -> Vec<ExprId> {
        match self {
            Self::WhiteNoise { vector, w, .. } => vec![*vector, *w],
            Self::Magic {
                vector,
                scale,
                distortion,
                ..
            } => vec![*vector, *scale, *distortion],
            Self::Brick {
                vector,
                color1,
                color2,
                mortar,
                scale,
                mortar_size,
                mortar_smooth,
                bias,
                brick_width,
                row_height,
                ..
            } => vec![
                *vector,
                *color1,
                *color2,
                *mortar,
                *scale,
                *mortar_size,
                *mortar_smooth,
                *bias,
                *brick_width,
                *row_height,
            ],
            Self::Gabor {
                vector,
                scale,
                frequency,
                anisotropy,
                orientation,
                ..
            } => vec![*vector, *scale, *frequency, *anisotropy, *orientation],
            _ => Vec::new(),
        }
    }
}

/// Evaluates a [`ScalarUnaryOp`] on `x` using Blender-compatible domain guards.
pub fn eval_scalar_unary(op: ScalarUnaryOp, x: f32) -> f32 {
    match op {
        ScalarUnaryOp::Abs => x.abs(),
        ScalarUnaryOp::Floor => x.floor(),
        ScalarUnaryOp::Ceil => x.ceil(),
        ScalarUnaryOp::Round => (x + 0.5).floor(),
        ScalarUnaryOp::Trunc => x.trunc(),
        ScalarUnaryOp::Fract => x - x.floor(),
        ScalarUnaryOp::Sqrt => x.max(0.0).sqrt(),
        ScalarUnaryOp::InverseSqrt => {
            if x > 0.0 {
                1.0 / x.sqrt()
            } else {
                0.0
            }
        }
        ScalarUnaryOp::Exp => x.exp(),
        ScalarUnaryOp::Ln => {
            if x > 0.0 {
                x.ln()
            } else {
                0.0
            }
        }
        ScalarUnaryOp::Sin => x.sin(),
        ScalarUnaryOp::Cos => x.cos(),
        ScalarUnaryOp::Tan => x.tan(),
        ScalarUnaryOp::Asin => x.clamp(-1.0, 1.0).asin(),
        ScalarUnaryOp::Acos => x.clamp(-1.0, 1.0).acos(),
        ScalarUnaryOp::Atan => x.atan(),
        ScalarUnaryOp::Sinh => x.sinh(),
        ScalarUnaryOp::Cosh => x.cosh(),
        ScalarUnaryOp::Tanh => x.tanh(),
        ScalarUnaryOp::Sign => {
            if x > 0.0 {
                1.0
            } else if x < 0.0 {
                -1.0
            } else {
                0.0
            }
        }
        ScalarUnaryOp::Radians => x.to_radians(),
        ScalarUnaryOp::Degrees => x.to_degrees(),
        ScalarUnaryOp::Saturate => x.clamp(0.0, 1.0),
        ScalarUnaryOp::Negate => -x,
        ScalarUnaryOp::Invert01 => 1.0 - x,
    }
}

/// Evaluates a [`ScalarBinaryOp`] on `(a, b)` using Blender-compatible zero guards.
pub fn eval_scalar_binary(op: ScalarBinaryOp, a: f32, b: f32) -> f32 {
    match op {
        ScalarBinaryOp::Add => a + b,
        ScalarBinaryOp::Subtract => a - b,
        ScalarBinaryOp::Multiply => a * b,
        ScalarBinaryOp::Divide => {
            if b.abs() < 1e-12 {
                0.0
            } else {
                a / b
            }
        }
        ScalarBinaryOp::Power => {
            if (a < 0.0 && b.fract() != 0.0) || (a == 0.0 && b <= 0.0) {
                0.0
            } else {
                a.powf(b)
            }
        }
        ScalarBinaryOp::Logarithm => {
            if a <= 0.0 || b <= 0.0 || (b - 1.0).abs() <= f32::EPSILON {
                0.0
            } else {
                a.ln() / b.ln()
            }
        }
        ScalarBinaryOp::Minimum => a.min(b),
        ScalarBinaryOp::Maximum => a.max(b),
        ScalarBinaryOp::Modulo => {
            if b.abs() < 1e-12 {
                0.0
            } else {
                a % b
            }
        }
        ScalarBinaryOp::FlooredModulo => {
            if b.abs() < 1e-12 {
                0.0
            } else {
                a.rem_euclid(b)
            }
        }
        ScalarBinaryOp::Snap => {
            if b.abs() < 1e-12 {
                0.0
            } else {
                (a / b).floor() * b
            }
        }
        ScalarBinaryOp::PingPong => {
            if b.abs() < 1e-12 {
                0.0
            } else {
                let t = ((a - b) / (2.0 * b)).fract();
                let u = if t < 0.0 { t + 1.0 } else { t };
                (u * 2.0 - 1.0).abs() * b
            }
        }
        ScalarBinaryOp::Atan2 => a.atan2(b),
        ScalarBinaryOp::GreaterThan => {
            if a > b {
                1.0
            } else {
                0.0
            }
        }
        ScalarBinaryOp::LessThan => {
            if a < b {
                1.0
            } else {
                0.0
            }
        }
    }
}

/// Evaluates a [`ScalarTernaryOp`] on `(a, b, c)`.
pub fn eval_scalar_ternary(op: ScalarTernaryOp, a: f32, b: f32, c: f32) -> f32 {
    match op {
        ScalarTernaryOp::MultiplyAdd => a.mul_add(b, c),
        ScalarTernaryOp::Compare => {
            if (a - b).abs() <= c.max(1e-5) {
                1.0
            } else {
                0.0
            }
        }
        ScalarTernaryOp::SmoothMin => {
            if c == 0.0 {
                a.min(b)
            } else {
                let h = (c - (a - b).abs()).max(0.0) / c;
                a.min(b) - h * h * h * c * (1.0 / 6.0)
            }
        }
        ScalarTernaryOp::SmoothMax => {
            if c == 0.0 {
                a.max(b)
            } else {
                let h = (c - (a - b).abs()).max(0.0) / c;
                a.max(b) + h * h * h * c * (1.0 / 6.0)
            }
        }
        ScalarTernaryOp::Wrap => {
            let range = b - c;
            if range == 0.0 {
                c
            } else {
                a - (range * ((a - c) / range).floor())
            }
        }
        ScalarTernaryOp::ClampMinMax => {
            if b < c {
                a.clamp(b, c)
            } else {
                a.clamp(c, b)
            }
        }
        ScalarTernaryOp::ClampRange => {
            let lo = b.min(c);
            let hi = b.max(c);
            a.clamp(lo, hi)
        }
    }
}
