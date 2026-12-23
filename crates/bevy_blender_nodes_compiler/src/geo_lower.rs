//! Lowers Blender `GeometryNodeTree` graphs (including nested `GeometryNodeGroup` calls,
//! multi-output topology/attribute nodes, `RepeatZone` loops, and modifier F-Curve drivers)
//! into a flat, topologically ordered SSA instruction list ([`GeoSsaProgram`]).

mod arc_star;
pub(crate) mod closures_bundles;
mod collections;
mod compare;
mod curve_fields;
pub(crate) mod curve_nodes;
mod curve_ops;
mod duplicate;
mod enable_output;
mod fields_attrs;
pub(crate) mod instance_nodes;
mod list_broadcast;
mod matrices_utils;
pub mod mesh_bevel;
pub mod mesh_boolean;
mod mesh_fields;
pub mod mesh_ops;
mod options;
mod output_attributes;
mod params;
pub(crate) mod scene_time;
pub(crate) mod spatial_queries;
mod strings;
mod textures;
pub(crate) mod volume_ops;
pub(crate) mod zones_vol;

use crate::sockets;
use bevy_blender_nodes_core::{
    AccumulateMode, AlignAxis, AlignPivot, AttributeFilterSpec, BlenderMathOp, BlenderVecMathOp,
    BooleanMathOp, CircleFillType, CompareOp, CurveType, DeleteMode, FieldStatOp, FieldValueType,
    FillMode, FillRule, FilletMode, GeometryComponent, IntegerMathOp, QuadMode, RenameAttrMode,
    TransferPatternMode, VectorRotateMode,
};
use bevy_blender_nodes_ir::{
    AttrDomainIr, ColorRampIr, CompilerDiagnostic, CurveMapIr, DiagnosticSeverity, DriverExprIr,
    GeoTreeIr, GraphNodeIr, InputSourceIr, NodeSocketIr, ProjectIr, SocketValue, ValueType,
};
use openpbr_core::expr::{ColorBlendMode, GradientKind, MapRangeInterp};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Register identifier inside a [`GeoSsaProgram`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct GeoReg(pub u32);

/// Data type mode of `FunctionNodeRandomValue`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RandomDataType {
    /// Scalar `f32` in `[min, max]`.
    Float,
    /// Integer `i32` in `[min, max]`.
    Int,
    /// Bernoulli `bool` with probability `p`.
    Bool,
    /// Component-wise `Vec3` in `[min, max]`.
    Vec3,
}

/// Scalar/vector storage type for named attributes and `Switch` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AttrStorageType {
    /// Scalar `f32`.
    Float,
    /// Signed 32-bit integer `i32`.
    Int,
    /// Boolean `bool`.
    Bool,
    /// 3D vector `Vec3`.
    Vec3,
    /// Linear RGBA color (`FLOAT_COLOR`, `BYTE_COLOR`).
    Color,
    /// Quaternion rotation `Quat`.
    Quat,
    /// 4x4 matrix `Mat4`.
    Mat4,
}

/// Attribute pattern source for `GeometryNodeTransferAttributes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransferPatternsSource {
    /// Constant or statically lowered pattern strings.
    Static(Vec<String>),
    /// Patterns filtered dynamically from an upstream geometry (`GeometryNodeGetAttributeNames`).
    FromGeoNames {
        /// Geometry register whose attribute names are collected.
        geo: GeoReg,
        /// Domain and data-type filter criteria.
        filter: AttributeFilterSpec,
    },
}

/// Value type carried by `GeometryNodeSwitch` / `GeometryNodeIndexSwitch` / `GeometryNodeMenuSwitch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SwitchValueType {
    /// Scalar `f32`.
    Float,
    /// Integer `i32`.
    Int,
    /// Boolean `bool`.
    Bool,
    /// 3D vector `Vec3`.
    Vec3,
    /// Color; RGBA when a branch carries alpha, else RGB.
    Color,
    /// Quaternion rotation `Quat`.
    Quat,
    /// Column-major 4x4 matrix `Mat4`.
    Mat4,
    /// Collection references are specialized into geometry branches during lowering.
    Collection,
    /// Object references are specialized into geometry branches during lowering.
    Object,
}

/// Output selector for `FunctionNodeSeparateTransform`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SeparateTransformOut {
    /// Translation vector component.
    Translation,
    /// Quaternion rotation component.
    Rotation,
    /// Scale vector component.
    Scale,
}

/// Output selector for `FunctionNodeMatrixSVD`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MatrixSvdOut {
    /// Left singular vectors matrix `U`.
    U,
    /// Singular values vector `S`.
    S,
    /// Right singular vectors matrix `V`.
    V,
}

/// Value type selector for `FunctionNodeHashValue`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HashDataType {
    /// Signed 32-bit integer hash.
    Int,
    /// Single-precision float hash.
    Float,
    /// 3D vector hash.
    Vector,
    /// RGBA color hash.
    Color,
    /// Quaternion rotation hash.
    Rotation,
    /// 4x4 matrix hash.
    Matrix,
    /// UTF-8 string hash.
    String,
}

/// Output selector for `ShaderNodeRadialTiling`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RadialTilingOut {
    /// `(x, y, 0)` segment coordinates.
    SegmentCoordinates,
    /// Segment integer ID as float.
    SegmentId,
    /// Width normalization factor at radius 1.
    SegmentWidth,
    /// CCW bisector angle in radians.
    SegmentRotation,
}

/// Inputs specific to one of the two Arc construction modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArcDefinition {
    /// Radius, start angle and sweep angle.
    Radius(GeoReg, GeoReg, GeoReg),
    /// Start, middle, end and offset angle.
    Points([GeoReg; 3], GeoReg),
}

/// Non-geometry output of a three-point Arc.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArcMeasurement {
    /// Circumcenter.
    Center,
    /// Z-up plane normal.
    Normal,
    /// Circumradius.
    Radius,
}

/// Selected output socket of `GeometryNodeSampleCurve`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SampleCurveOutput {
    /// Evaluated 3D position along spline.
    Position,
    /// Unit tangent direction along spline.
    Tangent,
    /// Minimum-twist frame normal along spline.
    Normal,
    /// Interpolated radius on a spline sampled through the Value socket.
    Radius,
}

/// Selected output socket of `GeometryNodeSplineParameter`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SplineParamKind {
    /// Normalized `[0, 1]` arc-length factor.
    Factor,
    /// Cumulative arc-length in meters.
    Length,
    /// Control-point index along spline.
    Index,
}

const fn default_keep_last_segment() -> bool {
    true
}

/// Resampling mode for `GeometryNodeResampleCurve` and `GeometryNodeCurveToPoints`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CurveResampleMode {
    /// Fixed number of uniform arc-length samples (`COUNT`).
    Count,
    /// Uniform arc-length spacing in meters (`LENGTH`).
    Length,
    /// Keep existing evaluated spline discretization (`EVALUATED`).
    Evaluated,
}

/// Selected output socket of Blender's `GeometryNodeAttributeDomainSize`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DomainSizeComponent {
    /// Vertex count of the mesh component.
    PointCount,
    /// Point count of the point-cloud component.
    CloudPointCount,
    /// Control point count across all curve splines.
    CurvePointCount,
    /// Edge count.
    EdgeCount,
    /// Polygon face count.
    FaceCount,
    /// Face-corner loop count.
    CornerCount,
    /// Curve spline count.
    SplineCount,
    /// Placed instance count.
    InstanceCount,
}

/// Summary statistic output of `GeometryNodeAttributeStatistic`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StatisticKind {
    /// Arithmetic mean.
    Mean,
    /// Median value.
    Median,
    /// Sum of elements.
    Sum,
    /// Minimum element.
    Min,
    /// Maximum element.
    Max,
    /// `Max - Min`.
    Range,
    /// Sample standard deviation.
    StdDev,
    /// Sample variance.
    Variance,
}

/// Rounding rule for Blender's Float to Integer node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IntegerRounding {
    /// Nearest, with ties away from zero.
    Round,
    /// Toward negative infinity.
    Floor,
    /// Toward positive infinity.
    Ceil,
    /// Toward zero.
    Truncate,
}

/// One typed SSA instruction in a lowered [`GeoSsaProgram`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GeoInstr {
    /// Convert a float field to a signed integer after rounding.
    FloatToInt(GeoReg, IntegerRounding),
    /// Root modifier's base input geometry (`NodeGroupInput.Geometry`).
    InputGeometry,
    /// Exposed modifier parameter read by canonical name.
    InputParam {
        /// Canonical Blender input name.
        name: String,
        /// Sanitized Rust field identifier.
        rust_ident: String,
        /// Default scalar value.
        default_value: f32,
        /// Whether this input is an `i32`.
        is_int: bool,
        /// Whether this input is a `bool`.
        is_bool: bool,
    },
    /// Three-component modifier input used in geometry fields.
    VectorParam {
        /// Canonical Blender input name.
        name: String,
        /// Generated Rust component field name.
        rust_ident: String,
        /// Authored XYZ value in Blender space.
        default_value: [f32; 3],
    },
    /// Linear RGBA modifier input used in geometry fields.
    ColorParam {
        /// Canonical Blender input name.
        name: String,
        /// Generated Rust component field name.
        rust_ident: String,
        /// Authored linear RGBA value.
        default_value: [f32; 4],
    },
    /// Menu modifier input as the [`bevy_blender_nodes_core::menu_tag`] of its item name.
    MenuParam {
        /// Canonical Blender input name.
        name: String,
        /// Generated Rust component field name.
        rust_ident: String,
        /// Tag of the authored item.
        default_tag: i32,
    },
    /// Column-major 4x4 matrix modifier input in Blender's Z-up axes.
    MatrixParam {
        /// Canonical Blender input name.
        name: String,
        /// Generated Rust component field name.
        rust_ident: String,
        /// Authored matrix, column-major.
        default_value: [f32; 16],
    },
    /// Modifier input socket driven by a Blender F-Curve [`DriverExprIr`].
    DrivenParam {
        /// Driver variable name -> canonical asset input name.
        variables: BTreeMap<String, String>,
        /// Parsed driver AST.
        expr: DriverExprIr,
    },
    /// Compile-time `f32` literal.
    ConstFloat(f32),
    /// Compile-time `i32` literal.
    ConstInt(i32),
    /// Compile-time `bool` literal.
    ConstBool(bool),
    /// Compile-time `Vec3` literal.
    ConstVec3([f32; 3]),
    /// Compile-time `Mat4` column-major literal.
    ConstMat4([f32; 16]),
    /// Datablock bound at export time. An unset socket has no datablock.
    ConstCollection(Option<String>),
    /// Exported object binding, or an unset Object socket.
    ConstObject(Option<String>),
    /// External curve or mesh object loaded via `GeometryNodeObjectInfo`.
    ObjectInfoGeometry {
        /// Blender object name.
        object_name: String,
        /// Column-major object-to-host transform, absent for ORIGINAL geometry.
        #[serde(default)]
        relative_transform: Option<[f32; 16]>,
    },
    /// Collection reference loaded via `GeometryNodeCollectionInfo`.
    CollectionInfo {
        /// Blender collection name.
        collection_name: String,
        /// Expose child entries individually for indexing.
        separate_children: bool,
    },
    /// Current element `Position` field.
    FieldPosition,
    /// Instance Rotation as a quaternion.
    InstanceRotation,
    /// Signed lengths of the instance axes.
    InstanceScale,
    /// Current element `Normal` field.
    FieldNormal,
    /// Current element `Index` / `ID` field.
    FieldIndex,
    /// Integer `id` attribute or element index for `GeometryNodeInputID`.
    FieldId,
    /// Current point/curve `Radius` field.
    FieldRadius,
    /// Built-in mesh field or topology query.
    MeshInput {
        /// Blender output to evaluate.
        field: bevy_blender_nodes_core::domain::MeshField,
        /// Field result type.
        ty: AttrStorageType,
        /// Per-face threshold for Is Face Planar.
        threshold: Option<GeoReg>,
    },
    /// Evaluated arc length of the current spline, including its closing segment.
    SplineLength,
    /// Number of control points in the current spline.
    SplinePointCount,
    /// Point-domain endpoint selection with spline-domain sizes.
    CurveEndpointSelection {
        /// Number of leading controls.
        start: GeoReg,
        /// Number of trailing controls.
        end: GeoReg,
    },
    /// Control point to spline lookup.
    CurveOfPoint {
        /// Global point index.
        point: GeoReg,
        /// Select Index in Curve instead of Curve Index.
        local: bool,
    },
    /// Neighboring control point lookup.
    OffsetPointInCurve {
        /// Global point index.
        point: GeoReg,
        /// Signed offset in controls.
        offset: GeoReg,
        /// Select Is Valid Offset instead of Point Index.
        validity: bool,
    },
    /// Spline parameter (`Factor`, `Length`, `Index`).
    SplineParameter {
        /// Selected spline parameter component.
        kind: SplineParamKind,
    },
    /// Named attribute read (`GeometryNodeInputNamedAttribute` or synthetic projection).
    FieldNamedAttribute {
        /// Attribute name.
        name: String,
        /// Domain the attribute is stored on, when known (captured attributes). Evaluation
        /// always reads in the field's evaluation domain, adapting from the stored domain.
        domain: Option<AttrDomainIr>,
        /// Expected value storage type.
        ty: AttrStorageType,
    },
    /// `ShaderNodeMath` scalar operation.
    Math {
        /// Math operator.
        op: BlenderMathOp,
        /// First operand.
        a: GeoReg,
        /// Second operand.
        b: GeoReg,
        /// Third operand.
        c: GeoReg,
        /// Clamp result to `[0, 1]`.
        clamp: bool,
    },
    /// `FunctionNodeBooleanMath` boolean operation.
    BooleanMath {
        /// Boolean operator.
        op: BooleanMathOp,
        /// First operand.
        a: GeoReg,
        /// Second operand.
        b: GeoReg,
    },
    /// `FunctionNodeIntegerMath` integer operation.
    IntegerMath {
        /// Integer operator.
        op: IntegerMathOp,
        /// First operand.
        a: GeoReg,
        /// Second operand.
        b: GeoReg,
        /// Third operand.
        c: GeoReg,
    },
    /// Exact integer comparison.
    CompareInt {
        /// Comparison relation.
        op: CompareOp,
        /// First integer.
        a: GeoReg,
        /// Second integer.
        b: GeoReg,
    },
    /// Vector or RGB comparison.
    CompareVector {
        /// Comparison relation.
        op: CompareOp,
        /// Reduction used before comparing.
        mode: bevy_blender_nodes_core::math_ops::VectorCompareMode,
        /// First vector.
        a: GeoReg,
        /// Second vector.
        b: GeoReg,
        /// C for dot product or Angle for direction.
        threshold: GeoReg,
        /// Equality tolerance.
        epsilon: GeoReg,
    },
    /// `FunctionNodeCompare` boolean comparison.
    CompareScalar {
        /// Comparison operator.
        op: CompareOp,
        /// Left operand.
        a: GeoReg,
        /// Right operand.
        b: GeoReg,
        /// Equality tolerance.
        epsilon: GeoReg,
    },
    /// `ShaderNodeMapRange` scalar remapping.
    MapRangeScalar {
        /// Input value.
        value: GeoReg,
        /// Source minimum.
        from_min: GeoReg,
        /// Source maximum.
        from_max: GeoReg,
        /// Target minimum.
        to_min: GeoReg,
        /// Target maximum.
        to_max: GeoReg,
        /// Step count for `STEPPED` mode.
        steps: GeoReg,
        /// Interpolation curve.
        interpolation: MapRangeInterp,
        /// Clamp result between `to_min` and `to_max`.
        clamp: bool,
    },
    /// `ShaderNodeClamp` (`MINMAX` or `RANGE`).
    ClampScalar {
        /// Input value.
        value: GeoReg,
        /// Minimum bound.
        min: GeoReg,
        /// Maximum bound.
        max: GeoReg,
        /// `true` for `RANGE` mode (swaps `min`/`max` if `min > max`).
        range_mode: bool,
    },
    /// `ShaderNodeMix` (`FLOAT` mode).
    MixFloat {
        /// Blend factor.
        factor: GeoReg,
        /// Value at `0.0`.
        a: GeoReg,
        /// Value at `1.0`.
        b: GeoReg,
        /// Clamp factor to `[0, 1]`.
        clamp_factor: bool,
    },
    /// Vector Mix with a separate weight per axis.
    MixVector {
        /// Three independent blend weights.
        factor: GeoReg,
        /// First vector.
        a: GeoReg,
        /// Second vector.
        b: GeoReg,
        /// Clamp each weight to the unit interval.
        clamp_factor: bool,
    },
    /// Quaternion interpolation along the shortest arc.
    MixRotation {
        /// Scalar interpolation factor.
        factor: GeoReg,
        /// Starting rotation.
        a: GeoReg,
        /// Ending rotation.
        b: GeoReg,
        /// Clamp factor to the unit interval.
        clamp_factor: bool,
    },
    /// `ShaderNodeMix` (`VECTOR` / `RGBA`) and `ShaderNodeMixRGB`.
    MixVec3 {
        /// Blend factor.
        factor: GeoReg,
        /// Vector at `0.0`.
        a: GeoReg,
        /// Vector at `1.0`.
        b: GeoReg,
        /// Clamp factor to `[0, 1]`.
        clamp_factor: bool,
        /// RGB blending operator. Vectors always use Mix.
        #[serde(default)]
        mode: ColorBlendMode,
        /// Saturate blended RGB channels.
        #[serde(default)]
        clamp_result: bool,
        /// A color mix, which blends alpha like Blender's `ramp_blend` when an input has it.
        #[serde(default)]
        color: bool,
    },
    /// `ShaderNodeValToRGB` color ramp evaluation.
    ColorRamp {
        /// Scalar factor in `[0, 1]`.
        factor: GeoReg,
        /// Extracted color ramp stops and interpolation mode.
        ramp: ColorRampIr,
    },
    /// Per-channel gamma correction with Blender's handling of non-positive inputs.
    Gamma {
        /// RGB input.
        color: GeoReg,
        /// Scalar exponent.
        gamma: GeoReg,
    },
    /// `ShaderNodeFloatCurve` 1D curve mapping.
    FloatCurve {
        /// Mix factor (`1.0` = full curve).
        factor: GeoReg,
        /// Scalar input value.
        value: GeoReg,
        /// Extracted curve control points.
        curve: CurveMapIr,
    },
    /// `ShaderNodeVectorMath` `Vector` output.
    VecMathVector {
        /// Vector math operator.
        op: BlenderVecMathOp,
        /// First vector.
        a: GeoReg,
        /// Second vector.
        b: GeoReg,
        /// Third vector.
        c: GeoReg,
        /// Scalar scale factor.
        scale: GeoReg,
    },
    /// `ShaderNodeVectorMath` `Value` output.
    VecMathValue {
        /// Vector math operator.
        op: BlenderVecMathOp,
        /// First vector.
        a: GeoReg,
        /// Second vector.
        b: GeoReg,
        /// Third vector.
        c: GeoReg,
        /// Scalar scale factor.
        scale: GeoReg,
    },
    /// `ShaderNodeCombineXYZ` / `FunctionNodeCombineColor`.
    CombineXyz {
        /// X / R component.
        x: GeoReg,
        /// Y / G component.
        y: GeoReg,
        /// Z / B component.
        z: GeoReg,
        /// Alpha of a color whose alpha may differ from 1; the result is then RGBA.
        alpha: Option<GeoReg>,
    },
    /// `ShaderNodeSeparateXYZ` / `FunctionNodeSeparateColor`.
    SeparateXyz {
        /// Source vector.
        vec: GeoReg,
        /// Component index (`0`, `1`, `2`, or `3` for a color's alpha).
        component: u8,
    },
    /// `ShaderNodeVectorRotate` (all rotation modes + `invert`).
    VectorRotate {
        /// Rotation mode (`AXIS_ANGLE`, `X_AXIS`, `Y_AXIS`, `Z_AXIS`, `EULER_XYZ`).
        mode: VectorRotateMode,
        /// Invert rotation direction.
        invert: bool,
        /// Input vector.
        vector: GeoReg,
        /// Pivot center.
        center: GeoReg,
        /// Rotation axis (for `AXIS_ANGLE`).
        axis: GeoReg,
        /// Angle in radians.
        angle: GeoReg,
        /// Extrinsic `XYZ` Euler vector (for `EULER_XYZ`).
        rotation: GeoReg,
    },
    /// `FunctionNodeAxesToRotation`.
    AxesToRotation {
        /// Local axis constrained to the primary direction.
        primary_axis: AlignAxis,
        /// Local axis aligned with the perpendicular part of the secondary direction.
        secondary_axis: AlignAxis,
        /// Primary direction field.
        primary: GeoReg,
        /// Secondary direction field.
        secondary: GeoReg,
    },
    /// `FunctionNodeAlignRotationToVector` (all primary and pivot axes + factor).
    AlignRotationToVector {
        /// Primary axis aligned toward `vector`.
        axis: AlignAxis,
        /// Pivot constraint axis (`AUTO`, `X`, `Y`, `Z`).
        pivot: AlignPivot,
        /// Optional base rotation input.
        rotation: Option<GeoReg>,
        /// Blend factor in `[0, 1]`.
        factor: GeoReg,
        /// Target direction vector.
        vector: GeoReg,
    },
    /// `FunctionNodeRotateVector`.
    RotateVector {
        /// Input vector.
        vector: GeoReg,
        /// Quaternion rotation.
        rotation: GeoReg,
    },
    /// `FunctionNodeRotateRotation`.
    RotateRotation {
        /// Base quaternion.
        rotation_a: GeoReg,
        /// Delta quaternion.
        rotation_b: GeoReg,
        /// Local vs global composition.
        local_space: bool,
    },
    /// `FunctionNodeRotationToEuler`.
    RotationToEuler {
        /// Input quaternion (or Euler coerced to quaternion).
        rotation: GeoReg,
    },
    /// `FunctionNodeEulerToRotation`.
    EulerToRotation {
        /// Extrinsic `XYZ` Euler angles in radians.
        euler: GeoReg,
    },
    /// `FunctionNodeAxisAngleToRotation`.
    AxisAngleToRotation {
        /// Axis vector.
        axis: GeoReg,
        /// Angle in radians.
        angle: GeoReg,
    },
    /// `FunctionNodeInvertRotation`.
    InvertRotation {
        /// Input quaternion.
        rotation: GeoReg,
    },
    /// `FunctionNodeRandomValue` (PCG32 hash matching Blender 5).
    RandomValue {
        /// Output type (`Float`, `Int`, `Bool`, `Vec3`).
        data_type: RandomDataType,
        /// Lower bound.
        min: GeoReg,
        /// Upper bound.
        max: GeoReg,
        /// Bernoulli probability (for `Bool`).
        probability: GeoReg,
        /// Optional explicit element `ID` field.
        id: Option<GeoReg>,
        /// Integer seed.
        seed: GeoReg,
    },
    /// `ShaderNodeTexChecker` 3D alternating cells (`Fac`).
    CheckerTexture3d {
        /// Optional coordinate override.
        vector: Option<GeoReg>,
        /// Cell scale.
        scale: GeoReg,
    },
    /// `ShaderNodeTexGradient` 3D gradient (`Fac`).
    GradientTexture3d {
        /// Optional coordinate override.
        vector: Option<GeoReg>,
        /// Gradient formula.
        kind: GradientKind,
    },
    /// Noise, Voronoi, Wave, White Noise, Magic, Brick and Gabor textures.
    ProceduralTexture {
        /// Node settings.
        kernel: openpbr_core::textures::TextureKernel,
        /// Requested socket.
        output: openpbr_core::textures::TextureOutput,
        /// Optional coordinate override (`None` = `Position`).
        vector: Option<GeoReg>,
        /// One register per entry of the kernel's socket list.
        inputs: Vec<GeoReg>,
    },
    /// Typed value `GeometryNodeSwitch` (non-`GEOMETRY` modes).
    SwitchValue {
        /// Static value type of this switch.
        ty: SwitchValueType,
        /// Boolean condition.
        cond: GeoReg,
        /// Value when `false`.
        if_false: GeoReg,
        /// Value when `true`.
        if_true: GeoReg,
    },
    /// Geometry-stream `GeometryNodeSwitch` (`GEOMETRY` mode).
    SwitchGeometry {
        /// Boolean condition.
        cond: GeoReg,
        /// Geometry when `false`.
        if_false: GeoReg,
        /// Geometry when `true`.
        if_true: GeoReg,
    },
    /// Multi-way `GeometryNodeIndexSwitch` (value mode).
    IndexSwitchValue {
        /// Static value type.
        ty: SwitchValueType,
        /// Integer selector index.
        index: GeoReg,
        /// Ordered candidate branches.
        branches: Vec<GeoReg>,
    },
    /// Multi-way `GeometryNodeIndexSwitch` (`GEOMETRY` mode).
    IndexSwitchGeometry {
        /// Integer selector index.
        index: GeoReg,
        /// Ordered candidate geometry branches.
        branches: Vec<GeoReg>,
    },
    /// `GeometryNodeSampleCurve` (`Position`, `Tangent`, `Normal`, or `Radius`).
    SampleCurve {
        /// Target curve geometry.
        curves: GeoReg,
        /// Normalized factor or arc-length parameter.
        param: GeoReg,
        /// `true` for `LENGTH` mode; `false` for `FACTOR` mode.
        use_length: bool,
        /// Parameterize across the total length of all splines.
        #[serde(default)]
        use_all_curves: bool,
        /// Spline index inside the curve object.
        curve_index: GeoReg,
        /// Selected output socket.
        output: SampleCurveOutput,
    },
    /// `GeometryNodeSampleCurve` evaluating an arbitrary `Value` field on the curve points.
    SampleCurveValue {
        /// Target curve geometry.
        curves: GeoReg,
        /// Value field evaluated on `curves`'s `Point` domain.
        value_field: GeoReg,
        /// Normalized factor or arc-length parameter.
        param: GeoReg,
        /// `true` for `LENGTH` mode; `false` for `FACTOR` mode.
        use_length: bool,
        /// Parameterize across the total length of all splines.
        use_all_curves: bool,
        /// Spline index inside the curve object.
        curve_index: GeoReg,
        /// Storage type of the sampled field (`Float`, `Int`, `Bool`, `Vec3`).
        ty: AttrStorageType,
    },
    /// `GeometryNodeCurveLength` total arc-length scalar.
    CurveLength {
        /// Target curve geometry.
        curves: GeoReg,
    },
    /// `GeometryNodeSampleIndex` reading an arbitrary field at `index_field` on `target_geo`.
    SampleIndex {
        /// Target geometry.
        target_geo: GeoReg,
        /// Evaluation domain on `target_geo`.
        domain: AttrDomainIr,
        /// Value field evaluated on `target_geo`.
        value_field: GeoReg,
        /// Element index expression.
        index_field: GeoReg,
        /// Clamp an out-of-range index to the first or last element.
        #[serde(default)]
        clamp: bool,
    },
    /// `GeometryNodeInputNamedAttribute.Exists` boolean field.
    FieldAttributeExists {
        /// Requested attribute name.
        name: String,
    },
    /// `GeometryNodeSampleNearest` returning nearest element index on `target_geo`.
    SampleNearest {
        /// Target geometry.
        target_geo: GeoReg,
        /// Element domain searched on `target_geo`.
        domain: AttrDomainIr,
        /// Query position (`None` = current `Position`).
        sample_position: Option<GeoReg>,
    },
    /// `GeometryNodeBlurAttribute` spatial smoothing field.
    BlurAttribute {
        /// Input field evaluated across elements before blurring.
        value: GeoReg,
        /// Iteration count (`<= 0` is a pass-through).
        iterations: GeoReg,
        /// Blend weight in `[0, 1]`.
        weight: GeoReg,
        /// Blender attribute storage type (`Float`, `Int`, `Bool`, `Vec3`).
        ty: AttrStorageType,
    },
    /// `GeometryNodeAccumulateField`.
    AccumulateField {
        /// Input value field evaluated on `domain`.
        value: GeoReg,
        /// Group ID field evaluated on `domain`.
        group_id: GeoReg,
        /// Accumulation evaluation domain.
        domain: AttrDomainIr,
        /// Leading, Trailing, or Total output mode.
        mode: AccumulateMode,
        /// Field value type.
        ty: FieldValueType,
    },
    /// `GeometryNodeFieldAtIndex`.
    FieldAtIndex {
        /// Input value field evaluated on `domain` at `index`.
        value: GeoReg,
        /// Element index evaluated in the caller domain.
        index: GeoReg,
        /// Target domain to index into.
        domain: AttrDomainIr,
        /// Field value type.
        ty: AttrStorageType,
    },
    /// `GeometryNodeFieldOnDomain`.
    FieldOnDomain {
        /// Source value field evaluated on `domain` and adapted to caller domain.
        value: GeoReg,
        /// Evaluation domain before adaptation.
        domain: AttrDomainIr,
        /// Field value type.
        ty: FieldValueType,
    },
    /// `GeometryNodeFieldAverage` / `FieldMinAndMax` / `FieldVariance`.
    FieldStat {
        /// Input value field evaluated on `domain`.
        value: GeoReg,
        /// Group ID field evaluated on `domain`.
        group_id: GeoReg,
        /// Source domain for reduction.
        domain: AttrDomainIr,
        /// Reduction operator (`Mean`, `Median`, `Min`, `Max`, `StdDev`, `Variance`).
        op: FieldStatOp,
        /// Field value type.
        ty: FieldValueType,
    },
    /// `GeometryNodeRenameAttribute`.
    RenameAttribute {
        /// Input geometry.
        geo: GeoReg,
        /// Single name vs prefix rename mode.
        mode: RenameAttrMode,
        /// Existing attribute name or prefix.
        old_name: String,
        /// Replacement attribute name or prefix.
        new_name: String,
        /// Whether to overwrite existing destination attributes (`bool`).
        overwrite: GeoReg,
    },
    /// `GeometryNodeTransferAttributes`.
    TransferAttributes {
        /// Target geometry receiving attributes.
        target: GeoReg,
        /// Source geometry supplying attributes.
        source: GeoReg,
        /// Exact or wildcard pattern match mode.
        mode: TransferPatternMode,
        /// Static patterns or filtered attribute names from `GetAttributeNames`.
        patterns: TransferPatternsSource,
        /// Invert matching (`Exclude Names` boolean).
        exclude_names: GeoReg,
        /// Optional target element ID fields indexed by `[Point, Edge, Face, Corner, Curve, Instance]`.
        target_ids: [Option<GeoReg>; 6],
        /// Optional source element ID fields indexed by `[Point, Edge, Face, Corner, Curve, Instance]`.
        source_ids: [Option<GeoReg>; 6],
    },
    /// `GeometryNodeSetID`.
    SetId {
        /// Input geometry.
        geo: GeoReg,
        /// Optional element selection mask.
        selection: Option<GeoReg>,
        /// Custom ID expression (`None` = current element index).
        id: Option<GeoReg>,
    },
    /// `GeometryNodeReplaceMaterial`.
    ReplaceMaterial {
        /// Input geometry.
        geo: GeoReg,
        /// Material slot index to replace (`None` = unmatched / no-op).
        old_index: Option<u16>,
        /// Replacement material slot index.
        new_index: u16,
    },
    /// `GeometryNodeAttributeDomainSize` scalar count.
    DomainSize {
        /// Target geometry.
        geo: GeoReg,
        /// Requested domain counter.
        component: DomainSizeComponent,
    },
    /// `GeometryNodeAttributeStatistic` scalar reduction.
    AttributeStatistic {
        /// Target geometry.
        geo: GeoReg,
        /// Reduction domain.
        domain: AttrDomainIr,
        /// Optional element selection mask.
        selection: Option<GeoReg>,
        /// Scalar attribute expression.
        attribute: GeoReg,
        /// Requested statistic.
        stat: StatisticKind,
    },
    /// `GeometryNodeStoreNamedAttribute` (and `CaptureAttribute` backing store).
    StoreNamedAttribute {
        /// Input geometry.
        geo: GeoReg,
        /// Target domain (`Point`, `Edge`, `Face`, `Corner`, `Instance`).
        domain: AttrDomainIr,
        /// Optional selection mask.
        selection: Option<GeoReg>,
        /// Attribute name.
        name: String,
        /// Value field.
        value: GeoReg,
        /// Value storage type.
        ty: AttrStorageType,
    },
    /// `GeometryNodeRemoveAttribute`.
    RemoveNamedAttribute {
        /// Input geometry.
        geo: GeoReg,
        /// Whether to interpret a single star as a wildcard.
        wildcard: bool,
        /// Attribute name to remove.
        name: String,
    },
    /// `GeometryNodeSetPosition`.
    SetPosition {
        /// Input geometry.
        geo: GeoReg,
        /// Optional point selection mask.
        selection: Option<GeoReg>,
        /// Optional replacement position field.
        position: Option<GeoReg>,
        /// Optional additive offset field.
        offset: Option<GeoReg>,
    },
    /// `GeometryNodeTransform` (`Transform Geometry`).
    TransformGeometry {
        /// Input geometry.
        geo: GeoReg,
        /// Translation vector.
        translation: GeoReg,
        /// Extrinsic `XYZ` Euler rotation in radians.
        rotation: GeoReg,
        /// Scale vector.
        scale: GeoReg,
    },
    /// Make referenced static meshes available to component edits inside instances.
    EditableGeometry {
        /// Preserve the source's hierarchy and the local frame of each child.
        geo: GeoReg,
    },
    /// Stable `GeometryNodeSortElements` permutation within the selected slots.
    SortElements {
        /// Geometry whose element order changes.
        geo: GeoReg,
        /// Domain on which selection and sort keys are evaluated.
        domain: AttrDomainIr,
        /// Optional selection field. Unselected elements keep their index.
        selection: Option<GeoReg>,
        /// Primary integer grouping field.
        group: GeoReg,
        /// Secondary floating-point sort key.
        weight: GeoReg,
    },
    /// Selected, independent copies produced by `GeometryNodeDuplicateElements`.
    DuplicateElements {
        /// Site geometry before duplication.
        geo: GeoReg,
        /// Source and duplicate index domain.
        domain: AttrDomainIr,
        /// Optional selection field, defaulting to all elements.
        selection: Option<GeoReg>,
        /// Copy count per selected source element.
        amount: GeoReg,
        /// Anonymous attribute backing the Duplicate Index output when consumed.
        index_name: Option<String>,
    },
    /// `GeometryNodeDeleteGeometry` across domains and modes.
    DeleteGeometry {
        /// Input geometry.
        geo: GeoReg,
        /// Element domain (`Point`, `Edge`, `Face`, `Instance`).
        domain: AttrDomainIr,
        /// Deletion mode (`All`, `EdgeFace`, `OnlyFace`).
        mode: DeleteMode,
        /// Boolean selection field.
        selection: GeoReg,
    },
    /// `GeometryNodeSeparateGeometry` (`Selection` or `Inverted` output).
    SeparateGeometry {
        /// Input geometry.
        geo: GeoReg,
        /// Element domain.
        domain: AttrDomainIr,
        /// Boolean selection field.
        selection: GeoReg,
        /// `true` for the `Inverted` output socket.
        inverted: bool,
    },
    /// Wrap each multi-input link in a separate identity instance.
    GeometryToInstance {
        /// Geometry registers in Blender's socket order.
        inputs: Vec<GeoReg>,
    },
    /// `GeometryNodeJoinGeometry`.
    JoinGeometry {
        /// Ordered input geometry registers.
        inputs: Vec<GeoReg>,
    },
    /// `GeometryNodeBoundBox` `Bounding Box` mesh output.
    BoundingBoxMesh {
        /// Include point cloud and curve radii.
        use_radius: GeoReg,
        /// Input geometry.
        geo: GeoReg,
    },
    /// `GeometryNodeBoundBox` `Min` or `Max` vector output.
    BoundingBoxBound {
        /// Include point cloud and curve radii.
        use_radius: GeoReg,
        /// Input geometry.
        geo: GeoReg,
        /// `true` for `Max`; `false` for `Min`.
        is_max: bool,
    },
    /// `GeometryNodeSeparateComponents` extracts one output of a geometry set.
    SeparateComponents {
        /// Input geometry.
        geo: GeoReg,
        /// Requested component.
        component: GeometryComponent,
    },
    /// `GeometryNodePointsToVertices` creates a mesh of loose vertices.
    PointsToVertices {
        /// Geometry with a point-cloud component.
        points: GeoReg,
        /// Optional selection evaluated on that component.
        selection: Option<GeoReg>,
    },
    /// Set Point Radius, scoped to point clouds.
    SetPointRadius {
        /// Source geometry.
        points: GeoReg,
        /// Optional selection field.
        selection: Option<GeoReg>,
        /// New point radius.
        radius: GeoReg,
    },
    /// Instances to Points, operating on outer instances only.
    InstancesToPoints {
        /// Source geometry.
        instances: GeoReg,
        /// Optional selection field.
        selection: Option<GeoReg>,
        /// Position field or instance origins.
        position: Option<GeoReg>,
        /// New point radius.
        radius: GeoReg,
    },
    /// `GeometryNodePoints` point-cloud primitive.
    PointsPrimitive {
        /// Number of points.
        count: GeoReg,
        /// Point position field.
        position: GeoReg,
        /// Point radius field.
        radius: GeoReg,
    },
    /// `GeometryNodeMeshToPoints`.
    MeshToPoints {
        /// Input mesh.
        mesh: GeoReg,
        /// Source domain (`Point` or `Face`).
        domain: AttrDomainIr,
        /// Optional source selection.
        selection: Option<GeoReg>,
        /// Optional point position override.
        position: Option<GeoReg>,
        /// Point radius.
        radius: GeoReg,
    },
    /// `GeometryNodeDistributePointsOnFaces` (`RANDOM` or `POISSON`).
    DistributePointsOnFaces {
        /// Surface mesh.
        mesh: GeoReg,
        /// Optional selection field, evaluated on face corners.
        selection: Option<GeoReg>,
        /// `Density` (`RANDOM`) or `Density Factor` (`POISSON`) field, evaluated on corners.
        weight: GeoReg,
        /// `Density Max` of the initial Poisson sampling.
        density_max: GeoReg,
        /// Minimum Poisson disk spacing in meters.
        distance_min: GeoReg,
        /// Integer seed.
        seed: GeoReg,
        /// `true` for `POISSON` disk mode.
        poisson_disk: bool,
        /// `use_legacy_normal`.
        legacy_normal: bool,
        /// Anonymous attribute holding the `Normal` output.
        normal_attr: String,
        /// Anonymous attribute holding the `Rotation` output.
        rotation_attr: String,
    },
    /// `GeometryNodeInstanceOnPoints` supporting both `CollectionInfo` and inline geometry.
    InstanceOnPoints {
        /// Carrier points.
        points: GeoReg,
        /// Optional instanced geometry or `CollectionInfo` stream.
        instance: Option<GeoReg>,
        /// Optional point selection mask.
        selection: Option<GeoReg>,
        /// Pick single child entry per point (`Pick Instance`).
        pick_instance: bool,
        /// Optional child entry index field.
        instance_index: Option<GeoReg>,
        /// Optional Euler rotation field.
        rotation: Option<GeoReg>,
        /// Optional scale field.
        scale: Option<GeoReg>,
    },
    /// `GeometryNodeTranslateInstances`.
    TranslateInstances {
        /// Input instances.
        instances: GeoReg,
        /// Optional instance selection mask.
        selection: Option<GeoReg>,
        /// Translation vector field.
        translation: GeoReg,
        /// Local vs global translation.
        local_space: bool,
    },
    /// `GeometryNodeRotateInstances`.
    RotateInstances {
        /// Input instances.
        instances: GeoReg,
        /// Optional instance selection mask.
        selection: Option<GeoReg>,
        /// Euler rotation delta field.
        rotation: GeoReg,
        /// Pivot point field; `None` is the origin.
        #[serde(default)]
        pivot: Option<GeoReg>,
        /// Local vs global rotation.
        local_space: bool,
    },
    /// `GeometryNodeScaleInstances`.
    ScaleInstances {
        /// Input instances.
        instances: GeoReg,
        /// Optional instance selection mask.
        selection: Option<GeoReg>,
        /// Scale multiplier field.
        scale: GeoReg,
        /// Scale center field; `None` is the origin.
        #[serde(default)]
        center: Option<GeoReg>,
        /// Local vs global scale.
        local_space: bool,
    },
    /// `GeometryNodeRealizeInstances`.
    RealizeInstances {
        /// Input geometry.
        geo: GeoReg,
        /// Instance-domain selection. Missing means selected.
        #[serde(default)]
        selection: Option<GeoReg>,
        /// Optional per-instance override of a finite depth.
        #[serde(default)]
        realize_all: Option<GeoReg>,
        /// Instance-domain depth. Missing means all levels.
        #[serde(default)]
        depth: Option<GeoReg>,
    },
    /// `GeometryNodeCurvePrimitiveLine`.
    CurveLine {
        /// Start point.
        start: GeoReg,
        /// End point.
        end: GeoReg,
    },
    /// `GeometryNodeCurvePrimitiveLine` (`DIRECTION` mode).
    CurveLineDirection {
        /// Start point.
        start: GeoReg,
        /// Line direction vector.
        direction: GeoReg,
        /// Line length in meters.
        length: GeoReg,
    },
    /// `GeometryNodeCurvePrimitiveCircle`.
    CurveCircle {
        /// Segment resolution.
        resolution: GeoReg,
        /// Circle radius.
        radius: GeoReg,
    },
    /// `GeometryNodeCurvePrimitiveCircle` (`POINTS` mode `Curve` output).
    CurveCirclePoints {
        /// Segment resolution.
        resolution: GeoReg,
        /// First circle point.
        p1: GeoReg,
        /// Second circle point.
        p2: GeoReg,
        /// Third circle point.
        p3: GeoReg,
    },
    /// `GeometryNodeCurvePrimitiveCircle` (`POINTS` mode `Center` output).
    CurveCircleCenter {
        /// First circle point.
        p1: GeoReg,
        /// Second circle point.
        p2: GeoReg,
        /// Third circle point.
        p3: GeoReg,
    },
    /// `GeometryNodeCurveStar` with an optional anonymous outer-point selection.
    CurveStar {
        /// Point count on each ring.
        points: GeoReg,
        /// Inner radius.
        inner: GeoReg,
        /// Outer radius.
        outer: GeoReg,
        /// Inner ring angular offset.
        twist: GeoReg,
        /// Storage name for the selection, empty when unlinked.
        selection: String,
    },
    /// `GeometryNodeCurveArc` in radius or three-point mode.
    CurveArc {
        /// Number of sampled points.
        resolution: GeoReg,
        /// Arc construction parameters.
        definition: ArcDefinition,
        /// Append the center and close the spline.
        connect: GeoReg,
        /// Select the opposite arc.
        invert: GeoReg,
    },
    /// Additional scalar or vector output of a three-point arc.
    ArcMeasure {
        /// At resolution two Blender constructs a line.
        resolution: GeoReg,
        /// Start, middle and end.
        points: [GeoReg; 3],
        /// Selected measurement.
        output: ArcMeasurement,
    },
    /// `GeometryNodeCurvePrimitiveQuadrilateral`.
    CurveQuadrilateral {
        /// Rectangle width along X.
        width: GeoReg,
        /// Rectangle height along Y.
        height: GeoReg,
    },
    /// `GeometryNodeCurvePrimitiveQuadrilateral` (non-rectangle modes).
    CurveQuadrilateralMode {
        /// Quadrilateral shape mode.
        mode: QuadMode,
        /// First parameter (scalar or point).
        a: GeoReg,
        /// Second parameter (scalar or point).
        b: GeoReg,
        /// Third parameter (scalar or point).
        c: GeoReg,
        /// Fourth parameter (scalar or point).
        d: GeoReg,
    },
    /// `GeometryNodeCurveSpiral`.
    CurveSpiral {
        /// Points per full revolution.
        resolution: GeoReg,
        /// Number of revolutions.
        rotations: GeoReg,
        /// Base radius.
        start_radius: GeoReg,
        /// Top radius.
        end_radius: GeoReg,
        /// Vertical rise along `+Z`.
        height: GeoReg,
        /// Reverse winding direction.
        reverse: bool,
    },
    /// `GeometryNodeCurveQuadraticBezier`.
    CurveQuadraticBezier {
        /// Segment subdivision count.
        resolution: GeoReg,
        /// Start point.
        start: GeoReg,
        /// Middle control point.
        middle: GeoReg,
        /// End point.
        end: GeoReg,
    },
    /// `GeometryNodeCurvePrimitiveBezierSegment`.
    CurveBezierSegment {
        /// Segment subdivision count.
        resolution: GeoReg,
        /// Start knot.
        start: GeoReg,
        /// Start outgoing handle.
        start_handle: GeoReg,
        /// End incoming handle.
        end_handle: GeoReg,
        /// End knot.
        end: GeoReg,
        /// `true` when handles are relative offsets (`OFFSET` mode).
        offset_handles: bool,
    },
    /// `GeometryNodeResampleCurve`.
    ResampleCurve {
        /// Input curves.
        curves: GeoReg,
        /// Spline-domain selection. Absent selects all splines.
        #[serde(default)]
        selection: Option<GeoReg>,
        /// Retain the endpoints of splines shorter than a nonzero step.
        #[serde(default = "default_keep_last_segment")]
        keep_last_segment: bool,
        /// Resampling mode (`Count`, `Length`, `Evaluated`).
        mode: CurveResampleMode,
        /// Sample count (for `Count`).
        count: GeoReg,
        /// Arc-length step (for `Length`).
        length: GeoReg,
    },
    /// `GeometryNodeTrimCurve` in factor or length mode.
    TrimCurve {
        /// Input curves.
        curves: GeoReg,
        /// Optional selection field, defaulting to all elements.
        #[serde(default)]
        selection: Option<GeoReg>,
        /// Whether both inputs are distances instead of factors.
        #[serde(default)]
        use_length: bool,
        /// Start of the interval.
        start: GeoReg,
        /// End of the interval.
        end: GeoReg,
    },
    /// `GeometryNodeReverseCurve`.
    ReverseCurve {
        /// Input curves.
        curves: GeoReg,
        /// Optional selection field, defaulting to all elements.
        #[serde(default)]
        selection: Option<GeoReg>,
    },
    /// `GeometryNodeCurveSplineType`.
    SetSplineType {
        /// Input curves.
        curves: GeoReg,
        /// Optional `Curve`-domain selection field.
        selection: Option<GeoReg>,
        /// Destination curve type (`Poly`, `CatmullRom`, `Bezier`, `Nurbs`).
        spline_type: CurveType,
    },
    /// `GeometryNodeSubdivideCurve`.
    SubdivideCurve {
        /// Input curves.
        curves: GeoReg,
        /// `Point`-domain integer subdivision cuts per segment.
        cuts: GeoReg,
    },
    /// `GeometryNodeFilletCurve`.
    FilletCurve {
        /// Input curves.
        curves: GeoReg,
        /// Corner rounding mode (`Bezier` or `Poly`).
        mode: FilletMode,
        /// `Point`-domain corner fillet radius.
        radius: GeoReg,
        /// Scalar boolean clamping adjacent fillet radii to edge length.
        limit_radius: GeoReg,
        /// `Point`-domain arc segment count in `Poly` mode.
        count: GeoReg,
    },
    /// `GeometryNodeFillCurve`.
    FillCurve {
        /// Input curves projected to the XY plane.
        curves: GeoReg,
        /// `Curve`-domain integer grouping key.
        group_id: GeoReg,
        /// Output polygon mode (`Triangles` or `Ngons`).
        mode: FillMode,
        /// Winding fill rule (`EvenOdd` or `NonZero`).
        fill_rule: FillRule,
    },
    /// `GeometryNodePointsToCurves`.
    PointsToCurves {
        /// Input point cloud.
        points: GeoReg,
        /// `Point`-domain curve group ID.
        group_id: GeoReg,
        /// `Point`-domain sort weight within each curve group.
        weight: GeoReg,
    },
    /// `GeometryNodeSetCurveRadius`.
    SetCurveRadius {
        /// Input curves.
        curves: GeoReg,
        /// Optional selection field, defaulting to all elements.
        #[serde(default)]
        selection: Option<GeoReg>,
        /// Radius scalar.
        radius: GeoReg,
    },
    /// `GeometryNodeSetCurveTilt`.
    SetCurveTilt {
        /// Input curves.
        curves: GeoReg,
        /// Optional selection field, defaulting to all elements.
        #[serde(default)]
        selection: Option<GeoReg>,
        /// Tilt angle in radians.
        tilt: GeoReg,
    },
    /// `GeometryNodeSetSplineCyclic`.
    SetSplineCyclic {
        /// Input curves.
        curves: GeoReg,
        /// Optional selection field, defaulting to all elements.
        #[serde(default)]
        selection: Option<GeoReg>,
        /// Whether to close each selected spline.
        cyclic: GeoReg,
    },
    /// `GeometryNodeSetSplineResolution`.
    SetSplineResolution {
        /// Input curves.
        curves: GeoReg,
        /// Optional selection field, defaulting to all elements.
        #[serde(default)]
        selection: Option<GeoReg>,
        /// Evaluated segments between consecutive controls.
        resolution: GeoReg,
    },
    /// `GeometryNodeCurveToMesh`.
    CurveToMesh {
        /// Path curves.
        curves: GeoReg,
        /// Optional profile cross-section curves.
        profile_curve: Option<GeoReg>,
        /// Profile radius scale multiplier.
        scale: GeoReg,
        /// Cap open ends of closed profiles.
        fill_caps: bool,
    },
    /// `GeometryNodeCurveToPoints`.
    CurveToPoints {
        /// Input curves.
        curves: GeoReg,
        /// Resampling mode.
        mode: CurveResampleMode,
        /// Point count (for `Count`).
        count: GeoReg,
        /// Point spacing (for `Length`).
        length: GeoReg,
    },
    /// `GeometryNodeMeshCube`.
    MeshCube {
        /// Box dimensions `[sx, sy, sz]`.
        size: GeoReg,
        /// Vertex count along X.
        vx: GeoReg,
        /// Vertex count along Y.
        vy: GeoReg,
        /// Vertex count along Z.
        vz: GeoReg,
    },
    /// `GeometryNodeMeshGrid`.
    MeshGrid {
        /// Width along X.
        size_x: GeoReg,
        /// Depth along Y.
        size_y: GeoReg,
        /// Vertices along X.
        vx: GeoReg,
        /// Vertices along Y.
        vy: GeoReg,
    },
    /// `GeometryNodeMeshCylinder`.
    MeshCylinder {
        /// Circumferential vertex count.
        vertices: GeoReg,
        /// Vertical ring segments.
        side_segments: GeoReg,
        /// Cylinder radius.
        radius: GeoReg,
        /// Cylinder height along Z.
        depth: GeoReg,
    },
    /// `GeometryNodeMeshCone`.
    MeshCone {
        /// Circumferential vertex count.
        vertices: GeoReg,
        /// Vertical ring segments.
        side_segments: GeoReg,
        /// Top radius.
        radius_top: GeoReg,
        /// Bottom radius.
        radius_bottom: GeoReg,
        /// Cone height along Z.
        depth: GeoReg,
    },
    /// `GeometryNodeMeshUVSphere`.
    MeshUvSphere {
        /// Longitudinal segments.
        segments: GeoReg,
        /// Latitudinal rings.
        rings: GeoReg,
        /// Sphere radius.
        radius: GeoReg,
    },
    /// `GeometryNodeMeshIcoSphere`.
    MeshIcoSphere {
        /// Sphere radius.
        radius: GeoReg,
        /// Subdivision levels (`0..=5`).
        subdivisions: GeoReg,
    },
    /// `GeometryNodeMeshCircle`.
    MeshCircle {
        /// Perimeter vertex count.
        vertices: GeoReg,
        /// Circle radius.
        radius: GeoReg,
        /// Fill topology (`None`, `Ngon`, `TriangleFan`).
        fill_type: CircleFillType,
    },
    /// `GeometryNodeMeshLine`.
    MeshLine {
        /// Vertex count.
        count: GeoReg,
        /// Start position.
        start_location: GeoReg,
        /// Step offset (or end position when `end_points` is `true`).
        offset: GeoReg,
        /// `true` for `END_POINTS` mode; `false` for `OFFSET` mode.
        end_points: bool,
    },
    /// `GeometryNodeExtrudeMesh` (`FACES` mode).
    ExtrudeMeshFaces {
        /// Input mesh.
        mesh: GeoReg,
        /// Optional face selection mask.
        selection: Option<GeoReg>,
        /// Optional displacement direction field. Blender supplies the face normal by default.
        offset: Option<GeoReg>,
        /// Per-face displacement multiplier.
        offset_scale: GeoReg,
    },
    /// `GeometryNodeScaleElements`.
    #[serde(alias = "ScaleElementsFaces")]
    ScaleElements {
        /// Input mesh.
        mesh: GeoReg,
        /// Scales edges instead of faces.
        #[serde(default)]
        edges: bool,
        /// Optional element selection mask.
        selection: Option<GeoReg>,
        /// Per-element scale factor.
        scale: GeoReg,
        /// Per-element center; `None` is the element's own center.
        #[serde(default)]
        center: Option<GeoReg>,
        /// Per-element axis in `Single Axis` mode; `None` scales uniformly.
        #[serde(default)]
        axis: Option<GeoReg>,
    },
    /// `GeometryNodeSubdivideMesh`.
    SubdivideMesh {
        /// Input mesh.
        mesh: GeoReg,
        /// Subdivision levels (`0..=6`).
        level: GeoReg,
    },
    /// `GeometryNodeTriangulate`.
    TriangulateMesh {
        /// Input mesh.
        mesh: GeoReg,
        /// Optional face selection.
        selection: Option<GeoReg>,
        /// Diagonal choice for quads.
        method: bevy_blender_nodes_core::QuadSplit,
    },
    /// `GeometryNodeFlipFaces`.
    FlipFaces {
        /// Input mesh.
        mesh: GeoReg,
        /// Optional face selection mask.
        selection: Option<GeoReg>,
    },
    /// `GeometryNodeMergePoints`.
    MergePoints {
        /// Input mesh or point cloud.
        geo: GeoReg,
        /// Optional point selection mask.
        selection: Option<GeoReg>,
        /// Optional integer merge group ID (`None` = unlinked Index default no-op).
        merge_id: Option<GeoReg>,
    },
    /// `GeometryNodeMergeByDistance`.
    MergeByDistance {
        /// Input mesh or point cloud.
        mesh: GeoReg,
        /// Optional point selection mask.
        selection: Option<GeoReg>,
        /// Distance clustering mode (`All` or `Connected`).
        mode: bevy_blender_nodes_core::MergeDistanceMode,
        /// Weld threshold in meters.
        distance: GeoReg,
    },
    /// `GeometryNodeSetShadeSmooth`.
    SetShadeSmooth {
        /// Input mesh.
        mesh: GeoReg,
        /// Optional face selection mask.
        selection: Option<GeoReg>,
        /// Smooth-shading boolean field.
        shade_smooth: GeoReg,
    },
    /// `GeometryNodeSetMaterial` / `GeometryNodeSetMaterialIndex`.
    SetMaterialIndex {
        /// Input mesh.
        mesh: GeoReg,
        /// Optional face selection mask.
        selection: Option<GeoReg>,
        /// Material slot index field.
        material_index: GeoReg,
    },
    /// Loop-carried geometry placeholder inside a [`Self::RepeatZone`] body.
    RepeatLoopGeo {
        /// Unique repeat-zone slot identifier.
        slot: u32,
    },
    /// Zero-based loop iteration counter inside a [`Self::RepeatZone`] body.
    RepeatLoopIteration {
        /// Unique repeat-zone slot identifier.
        slot: u32,
    },
    /// Bounded iterative `RepeatZone` (`0..=1024` iterations).
    RepeatZone {
        /// Unique repeat-zone slot identifier.
        slot: u32,
        /// Iteration count register.
        iterations: GeoReg,
        /// Initial geometry register entering `GeometryNodeRepeatInput`.
        init_geo: GeoReg,
        /// First body SSA register index (`loop_geo_reg`).
        body_start: GeoReg,
        /// Final body geometry register feeding `GeometryNodeRepeatOutput`.
        body_out_geo: GeoReg,
    },
    /// Zone, list, bundle, importer, sparse volume, Grease Pencil, and dynamic string ops.
    ZonesVol(Box<zones_vol::ZonesVolInstr>),
    /// `FunctionNodeCombineMatrix`.
    CombineMatrix([GeoReg; 16]),
    /// `FunctionNodeSeparateMatrix`.
    SeparateMatrix {
        /// Input matrix register.
        matrix: GeoReg,
        /// Column index (`0..4`).
        col: u8,
        /// Row index (`0..4`).
        row: u8,
    },
    /// `FunctionNodeCombineTransform`.
    CombineTransform {
        /// Translation vector register.
        translation: GeoReg,
        /// Rotation register.
        rotation: GeoReg,
        /// Scale vector register.
        scale: GeoReg,
    },
    /// `FunctionNodeSeparateTransform`.
    SeparateTransform {
        /// Input transform matrix register.
        transform: GeoReg,
        /// Selected output socket.
        output: SeparateTransformOut,
    },
    /// `FunctionNodeMatrixMultiply`.
    MatrixMultiply {
        /// Left-hand 4x4 matrix register.
        a: GeoReg,
        /// Right-hand 4x4 matrix register.
        b: GeoReg,
    },
    /// `FunctionNodeInvertMatrix`.
    InvertMatrix {
        /// Input 4x4 matrix register.
        matrix: GeoReg,
        /// When `true`, returns the `Invertible` boolean; otherwise returns inverted `Matrix`.
        want_invertible: bool,
    },
    /// `FunctionNodeTransposeMatrix`.
    TransposeMatrix(GeoReg),
    /// `FunctionNodeMatrixDeterminant`.
    MatrixDeterminant(GeoReg),
    /// `FunctionNodeMatrixSVD`.
    MatrixSvd {
        /// Input matrix register.
        matrix: GeoReg,
        /// Selected output (`U`, `S`, or `V`).
        output: MatrixSvdOut,
    },
    /// `FunctionNodeTransformPoint`.
    TransformPoint {
        /// Input point vector register.
        vector: GeoReg,
        /// Transform matrix register.
        transform: GeoReg,
    },
    /// `FunctionNodeTransformDirection`.
    TransformDirection {
        /// Input direction vector register.
        direction: GeoReg,
        /// Transform matrix register.
        transform: GeoReg,
    },
    /// `FunctionNodeProjectPoint`.
    ProjectPoint {
        /// Input point vector register.
        vector: GeoReg,
        /// Projection matrix register.
        transform: GeoReg,
    },
    /// `GeometryNodeTransform` in `Mode = Matrix`.
    TransformGeometryMatrix {
        /// Input geometry stream register.
        mesh: GeoReg,
        /// 4x4 transform matrix register.
        transform: GeoReg,
    },
    /// `FunctionNodeAlignEulerToVector`.
    AlignEulerToVector {
        /// Input Euler XYZ rotation.
        rotation: GeoReg,
        /// Blend factor.
        factor: GeoReg,
        /// Target direction vector.
        vector: GeoReg,
        /// Axis to align (`0=X, 1=Y, 2=Z`).
        axis: u8,
        /// Pivot constraint (`0=AUTO, 1=X, 2=Y, 3=Z`).
        pivot: u8,
    },
    /// `FunctionNodeRotateEuler`.
    RotateEuler {
        /// Input Euler XYZ rotation.
        rotation: GeoReg,
        /// Secondary Euler XYZ rotation.
        rotate_by: GeoReg,
        /// Axis-angle axis vector.
        axis: GeoReg,
        /// Axis-angle angle in radians.
        angle: GeoReg,
        /// `true` for `AXIS_ANGLE` mode, `false` for `EULER`.
        is_axis_angle: bool,
        /// `true` for `LOCAL` space, `false` for `OBJECT`.
        is_local: bool,
    },
    /// `FunctionNodeQuaternionToRotation`.
    QuaternionToRotation {
        /// Quaternion `W`.
        w: GeoReg,
        /// Quaternion `X`.
        x: GeoReg,
        /// Quaternion `Y`.
        y: GeoReg,
        /// Quaternion `Z`.
        z: GeoReg,
    },
    /// `FunctionNodeRotationToQuaternion`.
    RotationToQuaternion {
        /// Input quaternion rotation.
        rotation: GeoReg,
        /// Component index (`0=W, 1=X, 2=Y, 3=Z`).
        comp: u8,
    },
    /// `FunctionNodeRotationToAxisAngle`.
    RotationToAxisAngle {
        /// Input quaternion rotation.
        rotation: GeoReg,
        /// `true` for `Angle`, `false` for `Axis`.
        want_angle: bool,
    },
    /// `FunctionNodeHashValue`.
    HashValue {
        /// Value data type.
        data_type: HashDataType,
        /// Input value register.
        value: GeoReg,
        /// Optional alpha register for `RGBA`.
        alpha: Option<GeoReg>,
        /// Static string value for `STRING` mode.
        string_val: Option<String>,
        /// Integer hash seed.
        seed: GeoReg,
    },
    /// `ShaderNodeBlackbody`.
    Blackbody {
        /// Color temperature in Kelvin.
        temperature: GeoReg,
    },
    /// `ShaderNodeRadialTiling`.
    RadialTiling {
        /// Input 2D/3D coordinates.
        vector: GeoReg,
        /// Number of angular sides.
        sides: GeoReg,
        /// Corner roundness in `[0, 1]`.
        roundness: GeoReg,
        /// Normalize X into `[0, 1]` and shift Y by `+1`.
        normalize: bool,
        /// Selected output socket.
        output: RadialTilingOut,
    },
    /// Mesh primitives, mesh editing operations, and mesh conversion nodes.
    MeshOp(mesh_ops::MeshOpInstr),
    /// Curve setters and curve field inputs.
    CurveNode(curve_nodes::CurveNodeInstr),
    /// Instance and geometry component operations.
    InstanceNode(instance_nodes::InstanceNodeInstr),
    /// Mesh topology queries and shortest-path field nodes.
    MeshTopo(mesh_ops::MeshTopoInstr),
    /// Volume and grid nodes.
    VolumeOp(volume_ops::VolumeOpInstr),
    /// Spatial proximity, raycast, and surface-sampling field queries.
    SpatialQuery(spatial_queries::SpatialQueryInstr),
    /// Values and fields read from grid socket values.
    GridQuery(volume_ops::GridQueryInstr),
}

/// Complete lowered Geometry Nodes SSA program for a [`ProjectIr`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeoSsaProgram {
    /// Linear SSA instruction stream (`GeoReg(i)` indexes `instructions[i]`).
    pub instructions: Vec<GeoInstr>,
    /// Final output geometry register feeding `NodeGroupOutput.Geometry`.
    pub final_output: GeoReg,
    /// Registers of generic instructions that carry a grid socket value, such as the grid
    /// items of a Repeat zone.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub grid_regs: BTreeSet<GeoReg>,
}

impl GeoSsaProgram {
    /// Appends `instr` and returns its newly allocated [`GeoReg`].
    pub fn push(&mut self, instr: GeoInstr) -> GeoReg {
        let reg = GeoReg(self.instructions.len() as u32);
        self.instructions.push(instr);
        reg
    }

    /// Computes all transitive SSA registers reachable from `root`.
    pub fn reachable_from(&self, root: GeoReg) -> BTreeSet<GeoReg> {
        let mut set = BTreeSet::new();
        self.visit_reachable(root, &mut set);
        set
    }

    /// Collects all canonical asset parameter names that transitively influence `root`.
    pub fn param_dependencies(&self, root: GeoReg) -> BTreeSet<String> {
        let reachable = self.reachable_from(root);
        let mut out = BTreeSet::new();
        for r in reachable {
            match self.instructions.get(r.0 as usize) {
                Some(
                    GeoInstr::InputParam { name, .. }
                    | GeoInstr::VectorParam { name, .. }
                    | GeoInstr::ColorParam { name, .. }
                    | GeoInstr::MenuParam { name, .. }
                    | GeoInstr::MatrixParam { name, .. },
                ) => {
                    out.insert(name.clone());
                }
                Some(GeoInstr::DrivenParam { variables, expr }) => {
                    out.extend(expr.referenced_params(variables));
                }
                _ => {}
            }
        }
        out
    }

    fn visit_reachable(&self, r: GeoReg, visited: &mut BTreeSet<GeoReg>) {
        if !visited.insert(r) {
            return;
        }
        let Some(instr) = self.instructions.get(r.0 as usize) else {
            return;
        };
        for dep in instr.operand_regs() {
            self.visit_reachable(dep, visited);
        }
    }
}

impl GeoInstr {
    /// Returns `true` when this instruction produces a `GeoData` stream rather than a scalar/vector field.
    pub const fn produces_geometry(&self) -> bool {
        if let Self::ZonesVol(zv) = self {
            return zv.produces_geometry();
        }
        matches!(
            self,
            Self::InputGeometry
                | Self::ObjectInfoGeometry { .. }
                | Self::CollectionInfo { .. }
                | Self::SwitchGeometry { .. }
                | Self::IndexSwitchGeometry { .. }
                | Self::StoreNamedAttribute { .. }
                | Self::RemoveNamedAttribute { .. }
                | Self::RenameAttribute { .. }
                | Self::TransferAttributes { .. }
                | Self::SetId { .. }
                | Self::ReplaceMaterial { .. }
                | Self::SetPosition { .. }
                | Self::TransformGeometry { .. }
                | Self::TransformGeometryMatrix { .. }
                | Self::EditableGeometry { .. }
                | Self::SortElements { .. }
                | Self::DuplicateElements { .. }
                | Self::DeleteGeometry { .. }
                | Self::SeparateGeometry { .. }
                | Self::GeometryToInstance { .. }
                | Self::JoinGeometry { .. }
                | Self::BoundingBoxMesh { .. }
                | Self::SeparateComponents { .. }
                | Self::PointsToVertices { .. }
                | Self::InstancesToPoints { .. }
                | Self::SetPointRadius { .. }
                | Self::PointsPrimitive { .. }
                | Self::MeshToPoints { .. }
                | Self::DistributePointsOnFaces { .. }
                | Self::InstanceOnPoints { .. }
                | Self::TranslateInstances { .. }
                | Self::RotateInstances { .. }
                | Self::ScaleInstances { .. }
                | Self::RealizeInstances { .. }
                | Self::CurveLine { .. }
                | Self::CurveLineDirection { .. }
                | Self::CurveCircle { .. }
                | Self::CurveCirclePoints { .. }
                | Self::CurveStar { .. }
                | Self::CurveArc { .. }
                | Self::CurveQuadrilateral { .. }
                | Self::CurveQuadrilateralMode { .. }
                | Self::CurveSpiral { .. }
                | Self::CurveQuadraticBezier { .. }
                | Self::CurveBezierSegment { .. }
                | Self::ResampleCurve { .. }
                | Self::TrimCurve { .. }
                | Self::ReverseCurve { .. }
                | Self::SetSplineType { .. }
                | Self::SubdivideCurve { .. }
                | Self::FilletCurve { .. }
                | Self::FillCurve { .. }
                | Self::PointsToCurves { .. }
                | Self::SetCurveRadius { .. }
                | Self::SetCurveTilt { .. }
                | Self::SetSplineCyclic { .. }
                | Self::SetSplineResolution { .. }
                | Self::CurveToMesh { .. }
                | Self::CurveToPoints { .. }
                | Self::MeshCube { .. }
                | Self::MeshGrid { .. }
                | Self::MeshCylinder { .. }
                | Self::MeshCone { .. }
                | Self::MeshUvSphere { .. }
                | Self::MeshIcoSphere { .. }
                | Self::MeshCircle { .. }
                | Self::MeshLine { .. }
                | Self::ExtrudeMeshFaces { .. }
                | Self::ScaleElements { .. }
                | Self::SubdivideMesh { .. }
                | Self::TriangulateMesh { .. }
                | Self::FlipFaces { .. }
                | Self::MergeByDistance { .. }
                | Self::MergePoints { .. }
                | Self::SetShadeSmooth { .. }
                | Self::SetMaterialIndex { .. }
                | Self::RepeatLoopGeo { .. }
                | Self::RepeatZone { .. }
        ) || matches!(self, Self::MeshOp(op) if op.produces_geometry())
            || matches!(self, Self::CurveNode(op) if op.produces_geometry())
            || matches!(self, Self::InstanceNode(op) if op.produces_geometry())
            || matches!(self, Self::VolumeOp(_))
    }

    /// Returns `true` when this instruction builds topology, stochastic samples, spline frames, or
    /// structural attributes, anchoring any upstream `InputParam`s into `ExecStage::CpuCreation`.
    pub const fn is_creation_anchor(&self) -> bool {
        if let Self::ZonesVol(zv) = self {
            return zv.is_creation_anchor();
        }
        matches!(
            self,
            Self::RandomValue { .. }
                | Self::SortElements { .. }
                | Self::SampleCurve { .. }
                | Self::SampleCurveValue { .. }
                | Self::CurveLength { .. }
                | Self::DuplicateElements { .. }
                | Self::StoreNamedAttribute { .. }
                | Self::RemoveNamedAttribute { .. }
                | Self::RenameAttribute { .. }
                | Self::TransferAttributes { .. }
                | Self::SetId { .. }
                | Self::SeparateComponents { .. }
                | Self::PointsToVertices { .. }
                | Self::InstancesToPoints { .. }
                | Self::SetPointRadius { .. }
                | Self::PointsPrimitive { .. }
                | Self::MeshToPoints { .. }
                | Self::DistributePointsOnFaces { .. }
                | Self::RealizeInstances { .. }
                | Self::CurveLine { .. }
                | Self::CurveLineDirection { .. }
                | Self::CurveCircle { .. }
                | Self::CurveCirclePoints { .. }
                | Self::CurveStar { .. }
                | Self::CurveArc { .. }
                | Self::CurveQuadrilateral { .. }
                | Self::CurveQuadrilateralMode { .. }
                | Self::CurveSpiral { .. }
                | Self::CurveQuadraticBezier { .. }
                | Self::CurveBezierSegment { .. }
                | Self::ResampleCurve { .. }
                | Self::TrimCurve { .. }
                | Self::ReverseCurve { .. }
                | Self::SetSplineType { .. }
                | Self::SubdivideCurve { .. }
                | Self::FilletCurve { .. }
                | Self::FillCurve { .. }
                | Self::PointsToCurves { .. }
                | Self::SetCurveRadius { .. }
                | Self::SetCurveTilt { .. }
                | Self::SetSplineCyclic { .. }
                | Self::SetSplineResolution { .. }
                | Self::CurveToMesh { .. }
                | Self::CurveToPoints { .. }
                | Self::MeshCube { .. }
                | Self::MeshGrid { .. }
                | Self::MeshCylinder { .. }
                | Self::MeshCone { .. }
                | Self::MeshUvSphere { .. }
                | Self::MeshIcoSphere { .. }
                | Self::MeshCircle { .. }
                | Self::MeshLine { .. }
                | Self::ExtrudeMeshFaces { .. }
                | Self::ScaleElements { .. }
                | Self::SubdivideMesh { .. }
                | Self::TriangulateMesh { .. }
                | Self::FlipFaces { .. }
                | Self::MergeByDistance { .. }
                | Self::MergePoints { .. }
                | Self::RepeatZone { .. }
        ) || matches!(self, Self::MeshOp(op) if op.is_creation_anchor())
            || matches!(self, Self::CurveNode(op) if op.produces_geometry())
            || matches!(self, Self::InstanceNode(op) if op.produces_geometry())
            || matches!(self, Self::VolumeOp(op) if op.is_creation_anchor())
    }

    /// Direct SSA operand registers read by this instruction.
    pub fn operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::MeshInput { threshold, .. } => threshold.iter().copied().collect(),
            Self::InputGeometry
            | Self::InputParam { .. }
            | Self::VectorParam { .. }
            | Self::ColorParam { .. }
            | Self::MenuParam { .. }
            | Self::MatrixParam { .. }
            | Self::DrivenParam { .. }
            | Self::ConstFloat(_)
            | Self::ConstInt(_)
            | Self::ConstBool(_)
            | Self::ConstCollection(_)
            | Self::ConstObject(_)
            | Self::ConstVec3(_)
            | Self::ConstMat4(_)
            | Self::ObjectInfoGeometry { .. }
            | Self::CollectionInfo { .. }
            | Self::InstanceRotation
            | Self::InstanceScale
            | Self::FieldPosition
            | Self::FieldNormal
            | Self::FieldIndex
            | Self::FieldId
            | Self::FieldRadius
            | Self::SplineParameter { .. }
            | Self::SplineLength
            | Self::SplinePointCount
            | Self::FieldNamedAttribute { .. }
            | Self::FieldAttributeExists { .. }
            | Self::RepeatLoopGeo { .. }
            | Self::RepeatLoopIteration { .. } => Vec::new(),
            Self::FloatToInt(input, _) => vec![*input],
            Self::Math { a, b, c, .. } | Self::IntegerMath { a, b, c, .. } => vec![*a, *b, *c],
            Self::CurveEndpointSelection { start, end } => vec![*start, *end],
            Self::CurveOfPoint { point, .. } => vec![*point],
            Self::OffsetPointInCurve { point, offset, .. } => vec![*point, *offset],
            Self::BooleanMath { a, b, .. } | Self::CompareInt { a, b, .. } => vec![*a, *b],
            Self::CompareVector {
                a,
                b,
                threshold,
                epsilon,
                ..
            } => vec![*a, *b, *threshold, *epsilon],
            Self::CompareScalar { a, b, epsilon, .. } => vec![*a, *b, *epsilon],
            Self::MapRangeScalar {
                value,
                from_min,
                from_max,
                to_min,
                to_max,
                steps,
                ..
            } => vec![*value, *from_min, *from_max, *to_min, *to_max, *steps],
            Self::ClampScalar {
                value, min, max, ..
            } => vec![*value, *min, *max],
            Self::MixFloat { factor, a, b, .. }
            | Self::MixVector { factor, a, b, .. }
            | Self::MixRotation { factor, a, b, .. }
            | Self::MixVec3 { factor, a, b, .. } => {
                vec![*factor, *a, *b]
            }
            Self::Gamma { color, gamma } => vec![*color, *gamma],
            Self::ColorRamp { factor, .. } => vec![*factor],
            Self::FloatCurve { factor, value, .. } => vec![*factor, *value],
            _ => self.rotation_and_random_operand_regs(),
        }
    }

    fn rotation_and_random_operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::VecMathVector { a, b, c, scale, .. }
            | Self::VecMathValue { a, b, c, scale, .. } => vec![*a, *b, *c, *scale],
            Self::CombineXyz { x, y, z, alpha } => [*x, *y, *z].into_iter().chain(*alpha).collect(),
            Self::SeparateXyz { vec, .. } => vec![*vec],
            Self::VectorRotate {
                vector,
                center,
                axis,
                angle,
                rotation,
                ..
            } => vec![*vector, *center, *axis, *angle, *rotation],
            Self::AxesToRotation {
                primary, secondary, ..
            } => vec![*primary, *secondary],
            Self::AlignRotationToVector {
                rotation,
                factor,
                vector,
                ..
            } => {
                let mut v = vec![*factor, *vector];
                if let Some(r) = rotation {
                    v.push(*r);
                }
                v
            }
            Self::RotateVector { vector, rotation } => vec![*vector, *rotation],
            Self::RotateRotation {
                rotation_a,
                rotation_b,
                ..
            } => vec![*rotation_a, *rotation_b],
            Self::RotationToEuler { rotation } | Self::InvertRotation { rotation } => {
                vec![*rotation]
            }
            Self::EulerToRotation { euler } => vec![*euler],
            Self::AxisAngleToRotation { axis, angle } => vec![*axis, *angle],
            Self::RandomValue {
                min,
                max,
                probability,
                id,
                seed,
                ..
            } => {
                let mut v = vec![*min, *max, *probability, *seed];
                if let Some(i) = id {
                    v.push(*i);
                }
                v
            }
            _ => self.geometry_operand_regs(),
        }
    }

    fn geometry_operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::ProceduralTexture { vector, inputs, .. } => {
                inputs.iter().copied().chain(*vector).collect()
            }
            Self::CheckerTexture3d { vector, scale } => {
                let mut v = vec![*scale];
                if let Some(vr) = vector {
                    v.push(*vr);
                }
                v
            }
            Self::GradientTexture3d { vector, .. } => vector.iter().copied().collect(),
            Self::SwitchValue {
                cond,
                if_false,
                if_true,
                ..
            }
            | Self::SwitchGeometry {
                cond,
                if_false,
                if_true,
            } => vec![*cond, *if_false, *if_true],
            Self::IndexSwitchValue {
                index, branches, ..
            }
            | Self::IndexSwitchGeometry { index, branches } => {
                let mut v = vec![*index];
                v.extend(branches);
                v
            }
            Self::SampleCurve {
                curves,
                param,
                curve_index,
                ..
            } => vec![*curves, *param, *curve_index],
            Self::SampleCurveValue {
                curves,
                value_field,
                param,
                curve_index,
                ..
            } => vec![*curves, *value_field, *param, *curve_index],
            _ => self.query_and_attr_operand_regs(),
        }
    }

    fn query_and_attr_operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::CurveLength { curves } => vec![*curves],
            Self::SampleIndex {
                target_geo,
                value_field,
                index_field,
                ..
            } => vec![*target_geo, *value_field, *index_field],
            Self::SampleNearest {
                target_geo,
                sample_position,
                ..
            } => {
                let mut v = vec![*target_geo];
                if let Some(sp) = sample_position {
                    v.push(*sp);
                }
                v
            }
            Self::BlurAttribute {
                value,
                iterations,
                weight,
                ..
            } => vec![*value, *iterations, *weight],
            Self::AccumulateField {
                value, group_id, ..
            }
            | Self::FieldStat {
                value, group_id, ..
            } => vec![*value, *group_id],
            Self::FieldAtIndex { value, index, .. } => vec![*value, *index],
            Self::FieldOnDomain { value, .. } => vec![*value],
            Self::RenameAttribute { geo, overwrite, .. } => vec![*geo, *overwrite],
            Self::TransferAttributes {
                target,
                source,
                patterns,
                exclude_names,
                target_ids,
                source_ids,
                ..
            } => {
                let mut v = vec![*target, *source, *exclude_names];
                if let TransferPatternsSource::FromGeoNames { geo, .. } = patterns {
                    v.push(*geo);
                }
                v.extend(target_ids.iter().flatten().copied());
                v.extend(source_ids.iter().flatten().copied());
                v
            }
            Self::SetId { geo, selection, id } => {
                let mut v = vec![*geo];
                v.extend([*selection, *id].into_iter().flatten());
                v
            }
            Self::DomainSize { geo, .. }
            | Self::RemoveNamedAttribute { geo, .. }
            | Self::ReplaceMaterial { geo, .. } => vec![*geo],
            Self::BoundingBoxMesh { geo, use_radius }
            | Self::BoundingBoxBound {
                geo, use_radius, ..
            } => vec![*geo, *use_radius],
            Self::RealizeInstances {
                geo,
                selection,
                realize_all,
                depth,
            } => {
                let mut regs = vec![*geo];
                regs.extend([*selection, *realize_all, *depth].into_iter().flatten());
                regs
            }
            Self::AttributeStatistic {
                geo,
                selection,
                attribute,
                ..
            } => {
                let mut v = vec![*geo, *attribute];
                if let Some(s) = selection {
                    v.push(*s);
                }
                v
            }
            Self::StoreNamedAttribute {
                geo,
                selection,
                value,
                ..
            } => {
                let mut v = vec![*geo, *value];
                if let Some(s) = selection {
                    v.push(*s);
                }
                v
            }
            _ => self.mesh_edit_operand_regs(),
        }
    }

    fn mesh_edit_operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::SetPosition {
                geo,
                selection,
                position,
                offset,
            } => {
                let mut v = vec![*geo];
                v.extend([*selection, *position, *offset].into_iter().flatten());
                v
            }
            Self::TransformGeometry {
                geo,
                translation,
                rotation,
                scale,
            } => vec![*geo, *translation, *rotation, *scale],
            Self::SortElements {
                geo,
                selection,
                group,
                weight,
                ..
            } => {
                let mut regs = vec![*geo, *group, *weight];
                regs.extend(*selection);
                regs
            }
            Self::DuplicateElements {
                geo,
                amount,
                selection,
                ..
            } => {
                let mut operands = vec![*geo, *amount];
                operands.extend(*selection);
                operands
            }
            Self::DeleteGeometry { geo, selection, .. }
            | Self::SeparateGeometry { geo, selection, .. } => vec![*geo, *selection],
            Self::JoinGeometry { inputs } | Self::GeometryToInstance { inputs } => inputs.clone(),
            _ => self.point_and_instance_operand_regs(),
        }
    }

    fn point_and_instance_operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::InstancesToPoints {
                instances,
                selection,
                position,
                radius,
            } => [*instances, *radius]
                .into_iter()
                .chain(*selection)
                .chain(*position)
                .collect(),
            Self::SetPointRadius {
                points,
                selection,
                radius,
            } => [*points, *radius].into_iter().chain(*selection).collect(),
            Self::PointsPrimitive {
                count,
                position,
                radius,
            } => vec![*count, *position, *radius],
            Self::EditableGeometry { geo } | Self::SeparateComponents { geo, .. } => vec![*geo],
            Self::PointsToVertices { points, selection } => {
                std::iter::once(*points).chain(*selection).collect()
            }
            Self::MeshToPoints {
                mesh,
                selection,
                position,
                radius,
                ..
            } => [*mesh, *radius]
                .into_iter()
                .chain(*selection)
                .chain(*position)
                .collect(),
            Self::DistributePointsOnFaces {
                mesh,
                selection,
                weight,
                density_max,
                distance_min,
                seed,
                ..
            } => {
                let mut v = vec![*mesh, *weight, *density_max, *distance_min, *seed];
                if let Some(s) = selection {
                    v.push(*s);
                }
                v
            }
            Self::InstanceOnPoints {
                points,
                instance,
                selection,
                instance_index,
                rotation,
                scale,
                ..
            } => {
                let mut v = vec![*points];
                v.extend(
                    [*instance, *selection, *instance_index, *rotation, *scale]
                        .into_iter()
                        .flatten(),
                );
                v
            }
            Self::TranslateInstances {
                instances,
                selection,
                translation: vec_reg,
                ..
            } => {
                let mut v = vec![*instances, *vec_reg];
                v.extend(*selection);
                v
            }
            Self::RotateInstances {
                instances,
                selection,
                rotation: vec_reg,
                pivot: origin,
                ..
            }
            | Self::ScaleInstances {
                instances,
                selection,
                scale: vec_reg,
                center: origin,
                ..
            } => {
                let mut v = vec![*instances, *vec_reg];
                v.extend(*selection);
                v.extend(*origin);
                v
            }
            _ => self.curve_operand_regs(),
        }
    }

    fn curve_operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::CurveLine { start, end } => vec![*start, *end],
            Self::CurveLineDirection {
                start,
                direction,
                length,
            } => vec![*start, *direction, *length],
            Self::CurveCircle { resolution, radius } => vec![*resolution, *radius],
            Self::CurveCirclePoints {
                resolution,
                p1,
                p2,
                p3,
            } => vec![*resolution, *p1, *p2, *p3],
            Self::CurveCircleCenter { p1, p2, p3 } => vec![*p1, *p2, *p3],
            Self::CurveStar {
                points,
                inner,
                outer,
                twist,
                ..
            } => vec![*points, *inner, *outer, *twist],
            Self::CurveArc {
                resolution,
                definition,
                connect,
                invert,
            } => {
                let mut deps = vec![*resolution, *connect, *invert];
                match *definition {
                    ArcDefinition::Radius(r, start, sweep) => deps.extend([r, start, sweep]),
                    ArcDefinition::Points([a, b, c], offset) => deps.extend([a, b, c, offset]),
                }
                deps
            }
            Self::ArcMeasure {
                resolution,
                points: [a, b, c],
                ..
            } => vec![*resolution, *a, *b, *c],
            Self::CurveQuadrilateral { width, height } => vec![*width, *height],
            Self::CurveQuadrilateralMode { a, b, c, d, .. } => vec![*a, *b, *c, *d],
            Self::CurveSpiral {
                resolution,
                rotations,
                start_radius,
                end_radius,
                height,
                ..
            } => vec![*resolution, *rotations, *start_radius, *end_radius, *height],
            Self::CurveQuadraticBezier {
                resolution,
                start,
                middle,
                end,
            } => vec![*resolution, *start, *middle, *end],
            Self::CurveBezierSegment {
                resolution,
                start,
                start_handle,
                end_handle,
                end,
                ..
            } => vec![*resolution, *start, *start_handle, *end_handle, *end],
            _ => self.curve_edit_operand_regs(),
        }
    }

    fn curve_edit_operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::ResampleCurve {
                curves,
                selection,
                count,
                length,
                ..
            } => {
                let mut deps = vec![*curves, *count, *length];
                deps.extend(selection);
                deps
            }
            Self::CurveToPoints {
                curves,
                count,
                length,
                ..
            } => vec![*curves, *count, *length],
            Self::TrimCurve {
                curves,
                selection,
                start,
                end,
                ..
            } => {
                let mut deps = vec![*curves, *start, *end];
                deps.extend(selection);
                deps
            }
            Self::ReverseCurve { curves, selection }
            | Self::SetSplineType {
                curves, selection, ..
            } => {
                let mut deps = vec![*curves];
                deps.extend(selection);
                deps
            }
            Self::SubdivideCurve { curves, cuts } => vec![*curves, *cuts],
            Self::FilletCurve {
                curves,
                radius,
                limit_radius,
                count,
                ..
            } => vec![*curves, *radius, *limit_radius, *count],
            Self::FillCurve {
                curves, group_id, ..
            } => vec![*curves, *group_id],
            Self::PointsToCurves {
                points,
                group_id,
                weight,
            } => vec![*points, *group_id, *weight],
            Self::SetCurveRadius {
                curves,
                selection,
                radius: val,
            }
            | Self::SetCurveTilt {
                curves,
                selection,
                tilt: val,
            }
            | Self::SetSplineCyclic {
                curves,
                selection,
                cyclic: val,
            }
            | Self::SetSplineResolution {
                curves,
                selection,
                resolution: val,
            } => {
                let mut deps = vec![*curves, *val];
                deps.extend(selection);
                deps
            }
            Self::CurveToMesh {
                curves,
                profile_curve,
                scale,
                ..
            } => {
                let mut v = vec![*curves, *scale];
                if let Some(p) = profile_curve {
                    v.push(*p);
                }
                v
            }
            _ => self.mesh_prim_and_op_operand_regs(),
        }
    }

    fn mesh_prim_and_op_operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::MeshCube { size, vx, vy, vz } => vec![*size, *vx, *vy, *vz],
            Self::MeshGrid {
                size_x,
                size_y,
                vx,
                vy,
            } => vec![*size_x, *size_y, *vx, *vy],
            Self::MeshCylinder {
                vertices,
                side_segments,
                radius,
                depth,
            } => vec![*vertices, *side_segments, *radius, *depth],
            Self::MeshCone {
                vertices,
                side_segments,
                radius_top,
                radius_bottom,
                depth,
            } => vec![
                *vertices,
                *side_segments,
                *radius_top,
                *radius_bottom,
                *depth,
            ],
            Self::MeshUvSphere {
                segments,
                rings,
                radius,
            } => vec![*segments, *rings, *radius],
            Self::MeshIcoSphere {
                radius,
                subdivisions,
            } => vec![*radius, *subdivisions],
            Self::MeshCircle {
                vertices, radius, ..
            } => vec![*vertices, *radius],
            Self::MeshLine {
                count,
                start_location,
                offset,
                ..
            } => vec![*count, *start_location, *offset],
            _ => self.mesh_modifier_operand_regs(),
        }
    }

    fn mesh_modifier_operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::ExtrudeMeshFaces {
                mesh,
                selection,
                offset,
                offset_scale,
            } => {
                let mut deps = vec![*mesh, *offset_scale];
                deps.extend(*selection);
                deps.extend(*offset);
                deps
            }
            Self::ScaleElements {
                mesh,
                selection,
                scale,
                center,
                axis,
                ..
            } => {
                let mut deps = vec![*mesh, *scale];
                deps.extend(*selection);
                deps.extend(*center);
                deps.extend(*axis);
                deps
            }
            Self::SetShadeSmooth {
                mesh,
                selection,
                shade_smooth: val,
            }
            | Self::SetMaterialIndex {
                mesh,
                selection,
                material_index: val,
            } => {
                let mut v = vec![*mesh, *val];
                if let Some(s) = selection {
                    v.push(*s);
                }
                v
            }
            Self::SubdivideMesh { mesh, level } => vec![*mesh, *level],
            Self::TriangulateMesh {
                mesh, selection, ..
            }
            | Self::FlipFaces { mesh, selection } => {
                let mut v = vec![*mesh];
                if let Some(s) = selection {
                    v.push(*s);
                }
                v
            }
            Self::MergePoints {
                geo,
                selection,
                merge_id,
            } => {
                let mut v = vec![*geo];
                v.extend(selection.iter().copied());
                v.extend(merge_id.iter().copied());
                v
            }
            Self::MergeByDistance {
                mesh,
                selection,
                distance,
                ..
            } => {
                let mut v = vec![*mesh, *distance];
                if let Some(s) = selection {
                    v.push(*s);
                }
                v
            }
            Self::RepeatZone {
                iterations,
                init_geo,
                body_out_geo,
                ..
            } => vec![*iterations, *init_geo, *body_out_geo],
            Self::ZonesVol(zv) => zv.operand_regs(),
            Self::MeshOp(op) => op.operand_regs(),
            Self::CurveNode(op) => op.operand_regs(),
            Self::InstanceNode(op) => op.operand_regs(),
            Self::VolumeOp(op) => op.operand_regs(),
            Self::MeshTopo(op) => op.operand_regs(),
            Self::SpatialQuery(op) => op.operand_regs(),
            Self::GridQuery(op) => op.operand_regs(),
            _ => matrices_utils::operand_regs(self),
        }
    }
}

/// Lowers the root `GeometryNodeTree` (and all nested `GeometryNodeGroup` subtrees) of `project`
/// into a [`GeoSsaProgram`] plus any [`CompilerDiagnostic`]s.
pub fn lower_geometry_project(project: &ProjectIr) -> (GeoSsaProgram, Vec<CompilerDiagnostic>) {
    if let Some(baked) = params::bake_root_strings(project) {
        return lower_geometry_project(&baked);
    }
    let mut diagnostics = Vec::new();
    let mut prog = GeoSsaProgram {
        instructions: Vec::new(),
        final_output: GeoReg(0),
        grid_regs: BTreeSet::new(),
    };

    let Some(root_tree) = project.geo_trees.get(&project.root_geo_tree) else {
        diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: project.root_geo_tree.clone(),
            node: "<root>".to_string(),
            bl_idname: "GeometryNodeTree".to_string(),
            message: format!("root geometry tree `{}` not found", project.root_geo_tree),
        });
        let r = prog.push(GeoInstr::InputGeometry);
        prog.final_output = r;
        return (prog, diagnostics);
    };

    let mut root_bindings = BTreeMap::new();
    let in_geo = prog.push(GeoInstr::InputGeometry);
    let drivers = sockets::modifier_drivers(project, &mut diagnostics);

    for node in root_tree
        .nodes
        .iter()
        .filter(|n| n.bl_idname == "NodeGroupInput")
    {
        if let Some(socket) = node
            .outputs
            .iter()
            .find(|s| s.bl_idname == "NodeSocketGeometry")
        {
            root_bindings.insert(socket.identifier.clone(), in_geo);
        }
    }

    for inp in &project.inputs {
        let InputSourceIr::ModifierSocket { identifier } = &inp.source else {
            continue;
        };
        let reg = if matches!(inp.value_type, ValueType::Collection | ValueType::Object) {
            if drivers.contains_key(identifier.as_str()) {
                diagnostics.push(CompilerDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    tree: root_tree.name.clone(),
                    node: inp.name.clone(),
                    bl_idname: "NodeTreeInterface".into(),
                    message: "datablock bindings cannot be driven by a numeric F-Curve".into(),
                });
            }
            let socket = if inp.value_type == ValueType::Object {
                "NodeSocketObject"
            } else {
                "NodeSocketCollection"
            };
            literal_to_reg(&inp.default_value, socket, &mut prog)
        } else if let Some(drv) = drivers.get(identifier.as_str()) {
            prog.push(GeoInstr::DrivenParam {
                variables: drv.variables.clone(),
                expr: drv.expr.clone(),
            })
        } else {
            push_param(inp, &mut prog)
        };
        root_bindings.insert(identifier.clone(), reg);
    }

    let mut lctx = GeoLowerCtx {
        project,
        prog: &mut prog,
        diagnostics: &mut diagnostics,
        next_repeat_slot: 0,
        active_groups: BTreeSet::new(),
        collection_reads: Vec::new(),
        zones_vol: zones_vol::LowerExt::default(),
    };

    let final_reg = if project.output_attributes.is_empty() {
        lower_tree_output(root_tree, &root_bindings, None, &mut lctx, 0)
    } else {
        output_attributes::lower_root_with_output_attributes(root_tree, &root_bindings, &mut lctx)
    };
    lctx.prog.final_output = final_reg;
    collections::validate_sources(&mut lctx);
    volume_ops::validate(&prog, &root_tree.name, &mut diagnostics);
    (prog, diagnostics)
}

/// Pushes the parameter instruction reading modifier input `inp`.
fn push_param(inp: &bevy_blender_nodes_ir::AssetInputIr, prog: &mut GeoSsaProgram) -> GeoReg {
    if let Some(reg) = params::push_typed_param(inp, prog) {
        reg
    } else if matches!(inp.value_type, ValueType::Vec3 | ValueType::Rotation) {
        // Rotation sockets are authored and exposed as XYZ Euler angles in radians.
        prog.push(GeoInstr::VectorParam {
            name: inp.name.clone(),
            rust_ident: inp.rust_ident.clone(),
            default_value: inp.default_value.as_vec3(),
        })
    } else if inp.value_type == ValueType::Color {
        let default_value = match inp.default_value {
            SocketValue::Vec4(rgba) => rgba,
            ref other => {
                let [r, g, b] = other.as_vec3();
                [r, g, b, 1.0]
            }
        };
        prog.push(GeoInstr::ColorParam {
            name: inp.name.clone(),
            rust_ident: inp.rust_ident.clone(),
            default_value,
        })
    } else {
        prog.push(GeoInstr::InputParam {
            name: inp.name.clone(),
            rust_ident: inp.rust_ident.clone(),
            default_value: inp.default_value.as_f32(),
            is_int: inp.value_type == ValueType::Int,
            is_bool: inp.value_type == ValueType::Bool,
        })
    }
}

pub(super) struct GeoLowerCtx<'a> {
    pub(super) project: &'a ProjectIr,
    pub(super) prog: &'a mut GeoSsaProgram,
    pub(super) diagnostics: &'a mut Vec<CompilerDiagnostic>,
    next_repeat_slot: u32,
    active_groups: BTreeSet<String>,
    collection_reads: Vec<collections::SourceRead>,
    pub(super) zones_vol: zones_vol::LowerExt,
}

pub(super) struct TreeScope<'a> {
    pub(super) tree: &'a GeoTreeIr,
    pub(super) inputs: BTreeMap<String, GeoReg>,
    pub(super) memo: BTreeMap<(String, String), GeoReg>,
    pub(super) node_primary_geo: BTreeMap<String, GeoReg>,
    pub(super) resolving: BTreeSet<(String, String)>,
}

fn lower_tree_output(
    tree: &GeoTreeIr,
    inputs: &BTreeMap<String, GeoReg>,
    requested_out_id: Option<&str>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    lower_tree_sockets(tree, inputs, &[requested_out_id], ctx, depth)
        .pop()
        .unwrap_or_else(|| ctx.prog.push(GeoInstr::InputGeometry))
}

/// Error diagnostic on the root tree's output node.
fn unsupported_root_output(tree: &GeoTreeIr, message: &str, ctx: &mut GeoLowerCtx<'_>) {
    ctx.diagnostics.push(CompilerDiagnostic {
        severity: DiagnosticSeverity::Error,
        tree: tree.name.clone(),
        node: "<output>".into(),
        bl_idname: "NodeGroupOutput".into(),
        message: message.into(),
    });
}

/// Lowers several group output sockets of `tree` in one scope, so they share node results:
/// `None` requests the geometry output, `Some(identifier)` a named output socket.
fn lower_tree_sockets(
    tree: &GeoTreeIr,
    inputs: &BTreeMap<String, GeoReg>,
    requested: &[Option<&str>],
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Vec<GeoReg> {
    let fallback = |ctx: &mut GeoLowerCtx<'_>| {
        let reg = ctx.prog.push(GeoInstr::InputGeometry);
        vec![reg; requested.len()]
    };
    if ctx.active_groups.contains(&tree.name) {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: tree.name.clone(),
            node: "<cycle>".to_string(),
            bl_idname: "GeometryNodeGroup".to_string(),
            message: "recursive geometry group reference".to_string(),
        });
        return fallback(ctx);
    }
    sockets::validate(&tree.name, &tree.nodes, &tree.links, ctx.diagnostics);
    let mut outputs = tree
        .nodes
        .iter()
        .filter(|n| n.bl_idname == "NodeGroupOutput");
    let Some(sink) = outputs
        .clone()
        .find(|n| {
            n.properties
                .get("is_active_output")
                .is_some_and(SocketValue::as_bool)
        })
        .or_else(|| outputs.next())
    else {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: tree.name.clone(),
            node: "<output>".into(),
            bl_idname: "NodeGroupOutput".into(),
            message: "node group has no output node".into(),
        });
        return fallback(ctx);
    };
    let mut scope = TreeScope {
        tree,
        inputs: inputs.clone(),
        memo: BTreeMap::new(),
        node_primary_geo: BTreeMap::new(),
        resolving: BTreeSet::new(),
    };
    ctx.active_groups.insert(tree.name.clone());
    let regs = requested
        .iter()
        .map(|&requested_out_id| {
            let target = match requested_out_id {
                Some(id) => sink.inputs.iter().find(|s| s.identifier == id),
                None => sink
                    .inputs
                    .iter()
                    .find(|s| s.bl_idname == "NodeSocketGeometry"),
            };
            if let Some(target) = target {
                eval_geo_socket(sink, target, &mut scope, ctx, depth)
            } else {
                ctx.diagnostics.push(CompilerDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    tree: tree.name.clone(),
                    node: sink.name.clone(),
                    bl_idname: sink.bl_idname.clone(),
                    message: format!("missing requested group output socket {requested_out_id:?}"),
                });
                ctx.prog.push(GeoInstr::InputGeometry)
            }
        })
        .collect();
    ctx.active_groups.remove(&tree.name);
    regs
}

pub(super) fn find_geo_node<'a>(tree: &'a GeoTreeIr, name: &str) -> Option<&'a GraphNodeIr> {
    tree.nodes.iter().find(|n| n.name == name)
}

pub(super) fn has_incoming_link(tree: &GeoTreeIr, node_name: &str, sock_ident: &str) -> bool {
    tree.links
        .iter()
        .any(|l| l.to_node == node_name && l.to_socket == sock_ident)
}

pub(super) fn eval_geo_socket_in(
    node: &GraphNodeIr,
    sock_name: &str,
    fallback_idx: usize,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    if let Some(sock) = sockets::input(node, sock_name).or_else(|| node.inputs.get(fallback_idx)) {
        eval_geo_socket(node, sock, scope, ctx, depth)
    } else {
        ctx.prog.push(GeoInstr::ConstFloat(0.0))
    }
}

pub(super) fn eval_geo_socket_optional(
    node: &GraphNodeIr,
    sock_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let sock = sockets::input(node, sock_name)?;
    if has_incoming_link(scope.tree, &node.name, &sock.identifier) {
        Some(eval_geo_socket(node, sock, scope, ctx, depth))
    } else if sock_name == "Selection" && sock.default_value.as_ref().is_some_and(|v| !v.as_bool())
    {
        Some(ctx.prog.push(GeoInstr::ConstBool(false)))
    } else {
        None
    }
}

fn eval_geo_socket_vec3_if_nonidentity(
    node: &GraphNodeIr,
    sock_name: &str,
    identity: [f32; 3],
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let sock = sockets::input(node, sock_name)?;
    if has_incoming_link(scope.tree, &node.name, &sock.identifier) {
        Some(eval_geo_socket(node, sock, scope, ctx, depth))
    } else if let Some(def) = &sock.default_value {
        let v = def.as_vec3();
        if (v[0] - identity[0]).abs() > 1e-7
            || (v[1] - identity[1]).abs() > 1e-7
            || (v[2] - identity[2]).abs() > 1e-7
        {
            Some(ctx.prog.push(GeoInstr::ConstVec3(v)))
        } else {
            None
        }
    } else {
        None
    }
}

/// `ShaderNodeValToRGB`. Stop alphas interpolate like the color, so a second ramp of the
/// alphas gives the `Alpha` output and the color's alpha when a stop is not opaque.
fn lower_color_ramp(
    factor: GeoReg,
    ramp: ColorRampIr,
    alpha_output: bool,
    prog: &mut GeoSsaProgram,
) -> GeoReg {
    let opaque = ramp.stops.iter().all(|s| (s.color[3] - 1.0).abs() <= 1e-7);
    if opaque && !alpha_output {
        return prog.push(GeoInstr::ColorRamp { factor, ramp });
    }
    let alphas = ColorRampIr {
        interpolation: ramp.interpolation.clone(),
        stops: ramp
            .stops
            .iter()
            .map(|s| bevy_blender_nodes_ir::ColorRampStopIr {
                position: s.position,
                color: [s.color[3], s.color[3], s.color[3], 1.0],
            })
            .collect(),
    };
    let alpha_ramp = prog.push(GeoInstr::ColorRamp {
        factor,
        ramp: alphas,
    });
    let alpha = prog.push(GeoInstr::SeparateXyz {
        vec: alpha_ramp,
        component: 0,
    });
    if alpha_output {
        return alpha;
    }
    let rgb = prog.push(GeoInstr::ColorRamp { factor, ramp });
    let [x, y, z] = [0, 1, 2].map(|component| {
        prog.push(GeoInstr::SeparateXyz {
            vec: rgb,
            component,
        })
    });
    prog.push(GeoInstr::CombineXyz {
        x,
        y,
        z,
        alpha: Some(alpha),
    })
}

/// Lowers float socket `sock_name` unless it is unlinked and holds `identity`.
fn eval_geo_socket_f32_if_not(
    node: &GraphNodeIr,
    sock_name: &str,
    identity: f32,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let sock = sockets::input(node, sock_name)?;
    if has_incoming_link(scope.tree, &node.name, &sock.identifier) {
        return Some(eval_geo_socket(node, sock, scope, ctx, depth));
    }
    let value = sock.default_value.as_ref()?.as_f32();
    ((value - identity).abs() > 1e-7).then(|| ctx.prog.push(GeoInstr::ConstFloat(value)))
}

pub(super) fn eval_geo_socket(
    node: &GraphNodeIr,
    sock: &NodeSocketIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    if let Some(link) = scope
        .tree
        .links
        .iter()
        .find(|l| l.to_node == node.name && l.to_socket == sock.identifier)
    {
        return eval_geo_node_out(&link.from_node, &link.from_socket, scope, ctx, depth + 1);
    }

    if let Some(def) = &sock.default_value {
        return literal_to_reg(def, &sock.bl_idname, ctx.prog);
    }
    if sock.bl_idname == "NodeSocketGeometry" {
        return ctx.prog.push(GeoInstr::JoinGeometry { inputs: Vec::new() });
    }
    if sock.bl_idname == "NodeSocketCollection" {
        return ctx.prog.push(GeoInstr::ConstCollection(None));
    }
    if sock.bl_idname == "NodeSocketObject" {
        return ctx.prog.push(GeoInstr::ConstObject(None));
    }
    if sock.bl_idname == "NodeSocketMatrix" {
        return ctx.prog.push(GeoInstr::ConstMat4([
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ]));
    }
    ctx.prog.push(GeoInstr::ConstFloat(0.0))
}

fn eval_geo_idx(
    node: &GraphNodeIr,
    idx: usize,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    if let Some(s) = node.inputs.get(idx) {
        eval_geo_socket(node, s, scope, ctx, depth)
    } else {
        ctx.prog.push(GeoInstr::ConstFloat(0.0))
    }
}

fn literal_to_reg(val: &SocketValue, bl_idname: &str, prog: &mut GeoSsaProgram) -> GeoReg {
    if bl_idname == "NodeSocketObject"
        && let SocketValue::Str(name) = val
    {
        collections::object_binding(prog, name)
    } else if bl_idname == "NodeSocketMenu"
        && let SocketValue::Str(label) = val
    {
        prog.push(GeoInstr::ConstInt(bevy_blender_nodes_core::menu_tag(label)))
    } else if bl_idname == "NodeSocketCollection"
        && let SocketValue::Str(name) = val
    {
        collections::binding(prog, name)
    } else if let SocketValue::Vec4([r, g, b, a]) = *val
        && bl_idname.contains("Color")
        && (a - 1.0).abs() > 1e-7
    {
        // Only colors whose alpha matters become RGBA values.
        let [x, y, z, alpha] = [r, g, b, a].map(|c| prog.push(GeoInstr::ConstFloat(c)));
        prog.push(GeoInstr::CombineXyz {
            x,
            y,
            z,
            alpha: Some(alpha),
        })
    } else if bl_idname.contains("Vector")
        || bl_idname.contains("Rotation")
        || bl_idname.contains("Color")
    {
        prog.push(GeoInstr::ConstVec3(val.as_vec3()))
    } else if bl_idname == "NodeSocketString" {
        let s = match val {
            SocketValue::Str(s) => s.clone(),
            _ => String::new(),
        };
        prog.push(GeoInstr::ZonesVol(Box::new(
            zones_vol::ZonesVolInstr::ConstString(s),
        )))
    } else if bl_idname.contains("Int") {
        prog.push(GeoInstr::ConstInt(val.as_i32()))
    } else if bl_idname.contains("Bool") {
        prog.push(GeoInstr::ConstBool(val.as_bool()))
    } else {
        match val {
            SocketValue::Int(i) => prog.push(GeoInstr::ConstInt(*i)),
            SocketValue::Bool(b) => prog.push(GeoInstr::ConstBool(*b)),
            SocketValue::Vec3(v) => prog.push(GeoInstr::ConstVec3(*v)),
            SocketValue::Vec4(v) => prog.push(GeoInstr::ConstVec3([v[0], v[1], v[2]])),
            SocketValue::Mat4(m) => prog.push(GeoInstr::ConstMat4(*m)),
            _ => prog.push(GeoInstr::ConstFloat(val.as_f32())),
        }
    }
}

pub(super) fn node_prop_str<'a>(node: &'a GraphNodeIr, key: &str, default: &'a str) -> &'a str {
    node.properties
        .get(key)
        .and_then(SocketValue::as_str)
        .unwrap_or(default)
}

pub(super) fn parse_domain(s: &str) -> AttrDomainIr {
    match s {
        "EDGE" | "EDGES" => AttrDomainIr::Edge,
        "FACE" | "FACES" => AttrDomainIr::Face,
        "CORNER" | "CORNERS" => AttrDomainIr::Corner,
        "CURVE" | "SPLINE" => AttrDomainIr::Curve,
        "INSTANCE" | "INSTANCES" => AttrDomainIr::Instance,
        _ => AttrDomainIr::Point,
    }
}

pub(super) fn parse_attr_storage_type(s: &str) -> AttrStorageType {
    match s {
        "INT" => AttrStorageType::Int,
        "BOOLEAN" => AttrStorageType::Bool,
        "FLOAT_VECTOR" | "FLOAT2" => AttrStorageType::Vec3,
        "FLOAT_COLOR" | "BYTE_COLOR" => AttrStorageType::Color,
        "QUATERNION" => AttrStorageType::Quat,
        "FLOAT4X4" => AttrStorageType::Mat4,
        _ => AttrStorageType::Float,
    }
}

pub(super) fn parse_switch_value_type(s: &str) -> SwitchValueType {
    match s {
        "INT" | "MENU" => SwitchValueType::Int,
        "BOOLEAN" => SwitchValueType::Bool,
        "VECTOR" => SwitchValueType::Vec3,
        "RGBA" => SwitchValueType::Color,
        "ROTATION" => SwitchValueType::Quat,
        "MATRIX" => SwitchValueType::Mat4,
        "COLLECTION" => SwitchValueType::Collection,
        "OBJECT" => SwitchValueType::Object,
        _ => SwitchValueType::Float,
    }
}

pub(super) fn eval_geo_node_out(
    node_name: &str,
    out_ident: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let memo_key = (node_name.to_string(), out_ident.to_string());
    if let Some(&cached) = scope.memo.get(&memo_key) {
        return cached;
    }
    if !scope.resolving.insert(memo_key.clone()) {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: scope.tree.name.clone(),
            node: node_name.into(),
            bl_idname: "NodeLink".into(),
            message: format!("cyclic link at socket {out_ident:?}"),
        });
        return ctx.prog.push(GeoInstr::ConstFloat(0.0));
    }
    let Some(node) = find_geo_node(scope.tree, node_name) else {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: scope.tree.name.clone(),
            node: node_name.into(),
            bl_idname: "NodeLink".into(),
            message: format!("missing source of socket {out_ident:?}"),
        });
        return ctx.prog.push(GeoInstr::ConstFloat(0.0));
    };

    let Some(output) = node.outputs.iter().find(|s| s.identifier == out_ident) else {
        // The socket validation pass already reported the dangling edge.
        scope.resolving.remove(&memo_key);
        return ctx.prog.push(GeoInstr::ConstFloat(0.0));
    };
    let out_name = match node.bl_idname.as_str() {
        kind if kind.starts_with("GeometryNodeInputMesh") => out_ident,
        // A captured value can itself be named "Geometry". Domain Size also
        // has stable identifiers independent of the displayed socket names.
        "GeometryNodeDuplicateElements"
        | "GeometryNodeCaptureAttribute"
        | "GeometryNodeAttributeDomainSize"
        | "GeometryNodeSplineLength"
        | "GeometryNodeCurveOfPoint"
        | "GeometryNodeInputCurveHandlePositions"
        | "GeometryNodePointsOfCurve"
        | "GeometryNodeGetGeometryComponent"
        | "GeometryNodeInputInstanceBounds"
        | "GeometryNodeSplitToInstances"
        | "GeometryNodeBake"
        | "GeometryNodeOffsetPointInCurve"
        | "GeometryNodeSeparateComponents"
        | "GeometryNodeMenuSwitch"
        | "GeometryNodeInputSceneTime"
        | "GeometryNodeFieldToGrid" => out_ident,
        _ => output.name.as_str(),
    };
    let reg = lower_resolved_node(node, out_ident, out_name, scope, ctx, depth);
    let reg = volume_ops::grid_function(ctx.prog, reg);
    let reg = list_broadcast::broadcast_lists(node, reg, scope, ctx);

    scope.resolving.remove(&memo_key);
    scope.memo.insert(memo_key, reg);
    reg
}

/// Validates a found node and dispatches it to the lowering family that owns it.
fn lower_resolved_node(
    node: &GraphNodeIr,
    out_ident: &str,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let validation = options::validate(node, scope.tree, out_name);
    if let Err(message) = validation {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: scope.tree.name.clone(),
            node: node.name.clone(),
            bl_idname: node.bl_idname.clone(),
            message,
        });
        ctx.prog.push(GeoInstr::ConstFloat(0.0))
    } else if let Some(r) = zones_vol::intercept_node(node, out_ident, out_name, scope, ctx, depth)
    {
        r
    } else if let Ok(Some(value)) = strings::query(scope.tree, node, out_ident) {
        ctx.prog.push(value)
    } else if let Err(message) = strings::query(scope.tree, node, out_ident) {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: scope.tree.name.clone(),
            node: node.name.clone(),
            bl_idname: node.bl_idname.clone(),
            message,
        });
        ctx.prog.push(GeoInstr::ConstFloat(0.0))
    } else if let Some(r) = lower_group_or_io_node(node, out_ident, scope, ctx, depth) {
        r
    } else if let Some(r) = curve_fields::lower(node, out_name, scope, ctx, depth) {
        r
    } else if let Some(r) = curve_nodes::lower(node, out_name, scope, ctx, depth) {
        r
    } else if let Some(r) = instance_nodes::lower(node, out_ident, out_name, scope, ctx, depth) {
        r
    } else if let Some(r) = mesh_ops::lower(node, out_ident, out_name, scope, ctx, depth) {
        r
    } else if let Some(r) = curve_ops::lower(node, out_name, scope, ctx, depth) {
        r
    } else if let Some(r) = volume_ops::lower(node, out_name, scope, ctx, depth) {
        r
    } else if let Some(r) = lower_attribute_or_query_node(node, out_name, scope, ctx, depth) {
        r
    } else if let Some(r) = lower_mesh_primitive_or_op_node(node, out_name, scope, ctx, depth) {
        r
    } else if let Some(r) = lower_curve_node(node, out_name, scope, ctx, depth) {
        r
    } else if let Some(r) = lower_instance_or_point_node(node, out_name, scope, ctx, depth) {
        r
    } else if let Some(r) = lower_math_or_rotation_node(node, out_name, scope, ctx, depth) {
        r
    } else if let Some(r) = lower_texture_or_switch_node(node, out_name, scope, ctx, depth) {
        r
    } else if let Some(r) = matrices_utils::lower(node, out_name, scope, ctx, depth) {
        r
    } else {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: scope.tree.name.clone(),
            node: node.name.clone(),
            bl_idname: node.bl_idname.clone(),
            message: format!(
                "unsupported Geometry Node `{}` in the supported profile",
                node.bl_idname
            ),
        });
        ctx.prog.push(GeoInstr::ConstFloat(0.0))
    }
}

fn lower_group_or_io_node(
    node: &GraphNodeIr,
    out_ident: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "NodeGroupInput" => Some(scope.inputs.get(out_ident).copied().unwrap_or_else(|| {
            ctx.diagnostics.push(CompilerDiagnostic {
                severity: DiagnosticSeverity::Error,
                tree: scope.tree.name.clone(),
                node: node.name.clone(),
                bl_idname: node.bl_idname.clone(),
                message: format!("unbound geometry group input socket {out_ident:?}"),
            });
            ctx.prog.push(GeoInstr::ConstFloat(0.0))
        })),
        "NodeReroute" => Some(eval_geo_socket_in(node, "Input", 0, scope, ctx, depth + 1)),
        "GeometryNodeGroup" => {
            let sub_name = node_prop_str(node, "node_tree", "");
            if let Some(sub_tree) = ctx.project.geo_trees.get(sub_name) {
                let mut sub_inputs = BTreeMap::new();
                for sock in &node.inputs {
                    let r = eval_geo_socket(node, sock, scope, ctx, depth + 1);
                    sub_inputs.insert(sock.identifier.clone(), r);
                }
                closures_bundles::enter_group(ctx);
                let out = lower_tree_output(sub_tree, &sub_inputs, Some(out_ident), ctx, depth + 1);
                closures_bundles::exit_group(ctx);
                Some(out)
            } else {
                ctx.diagnostics.push(CompilerDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    tree: scope.tree.name.clone(),
                    node: node.name.clone(),
                    bl_idname: node.bl_idname.clone(),
                    message: format!("referenced GeometryNodeGroup `{sub_name}` is missing"),
                });
                Some(ctx.prog.push(GeoInstr::InputGeometry))
            }
        }
        "FunctionNodeInputBool"
        | "FunctionNodeInputInt"
        | "FunctionNodeInputVector"
        | "FunctionNodeInputRotation"
        | "FunctionNodeInputColor"
        | "ShaderNodeValue" => {
            let socket = node.outputs.iter().find(|s| s.identifier == out_ident)?;
            let value = if node.bl_idname == "ShaderNodeValue" {
                socket.default_value.as_ref()
            } else {
                sockets::function_literal(node)
            }?;
            Some(literal_to_reg(value, &socket.bl_idname, ctx.prog))
        }
        "GeometryNodeInputObject" => Some(collections::object_binding(
            ctx.prog,
            node_prop_str(node, "object", ""),
        )),
        "GeometryNodeInputCollection" => Some(collections::binding(
            ctx.prog,
            node_prop_str(node, "collection", ""),
        )),
        "GeometryNodeObjectInfo" if out_ident != "Geometry" => Some(
            collections::lower_info_transform(node, out_ident, scope, ctx, depth),
        ),
        "GeometryNodeCollectionInfo" | "GeometryNodeObjectInfo" => {
            Some(collections::lower_info(node, scope, ctx, depth))
        }
        "GeometryNodeRepeatOutput" => Some(lower_repeat_zone(node, scope, ctx, depth)),
        _ => None,
    }
}

fn lower_repeat_zone(
    repeat_out: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let repeat_inputs = scope
        .tree
        .nodes
        .iter()
        .filter(|n| n.bl_idname == "GeometryNodeRepeatInput");
    let repeat_in_opt = repeat_inputs
        .clone()
        .find(|n| n.paired_output_node.as_deref() == Some(repeat_out.name.as_str()))
        .or_else(|| {
            let mut unpaired = repeat_inputs.filter(|n| n.paired_output_node.is_none());
            unpaired.next().filter(|_| unpaired.next().is_none())
        });
    let Some(repeat_in) = repeat_in_opt else {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: scope.tree.name.clone(),
            node: repeat_out.name.clone(),
            bl_idname: repeat_out.bl_idname.clone(),
            message: "RepeatOutput has no paired RepeatInput node".to_string(),
        });
        return ctx.prog.push(GeoInstr::InputGeometry);
    };

    let iterations = eval_geo_socket_in(repeat_in, "Iterations", 0, scope, ctx, depth + 1);
    let Some(geometry) = repeat_out
        .inputs
        .iter()
        .find(|s| s.bl_idname == "NodeSocketGeometry")
    else {
        return ctx.prog.push(GeoInstr::InputGeometry);
    };
    let Some(initial) = repeat_in
        .inputs
        .iter()
        .find(|s| s.identifier == geometry.identifier)
    else {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: scope.tree.name.clone(),
            node: repeat_in.name.clone(),
            bl_idname: repeat_in.bl_idname.clone(),
            message: format!("missing paired geometry socket {:?}", geometry.identifier),
        });
        return ctx.prog.push(GeoInstr::InputGeometry);
    };
    let init_geo = eval_geo_socket(repeat_in, initial, scope, ctx, depth + 1);

    let slot = ctx.next_repeat_slot;
    ctx.next_repeat_slot += 1;

    let loop_geo = ctx.prog.push(GeoInstr::RepeatLoopGeo { slot });
    let loop_iter = ctx.prog.push(GeoInstr::RepeatLoopIteration { slot });

    let mut body_scope = TreeScope {
        tree: scope.tree,
        inputs: scope.inputs.clone(),
        memo: BTreeMap::new(),
        node_primary_geo: BTreeMap::new(),
        resolving: BTreeSet::new(),
    };
    body_scope.memo.insert(
        (repeat_in.name.clone(), geometry.identifier.clone()),
        loop_geo,
    );
    body_scope
        .memo
        .insert((repeat_in.name.clone(), "Iteration".to_string()), loop_iter);
    let body_out_geo = eval_geo_socket(repeat_out, geometry, &mut body_scope, ctx, depth + 1);
    ctx.prog.push(GeoInstr::RepeatZone {
        slot,
        iterations,
        init_geo,
        body_start: loop_geo,
        body_out_geo,
    })
}

fn lower_attribute_or_query_node(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    if let Some(reg) = mesh_fields::lower(node, out_name, scope, ctx, depth) {
        return Some(reg);
    }
    if let fields_attrs::LowerOutcome::Handled(res) =
        fields_attrs::lower(node, out_name, scope, ctx, depth)
    {
        return res;
    }
    if let Some(reg) = spatial_queries::lower(node, out_name, scope, ctx, depth) {
        return Some(reg);
    }
    match node.bl_idname.as_str() {
        "GeometryNodeInputSceneTime" => Some(scene_time::lower(node, out_name, scope, ctx)),
        "GeometryNodeInputInstanceRotation" => Some(ctx.prog.push(GeoInstr::InstanceRotation)),
        "GeometryNodeInputInstanceScale" => Some(ctx.prog.push(GeoInstr::InstanceScale)),
        "GeometryNodeInputPosition" => Some(ctx.prog.push(GeoInstr::FieldPosition)),
        "GeometryNodeInputNormal" => Some(ctx.prog.push(GeoInstr::FieldNormal)),
        "GeometryNodeInputIndex" => Some(ctx.prog.push(GeoInstr::FieldIndex)),
        "GeometryNodeInputID" => Some(ctx.prog.push(GeoInstr::FieldId)),
        "GeometryNodeDuplicateElements" => {
            Some(duplicate::lower(node, out_name, scope, ctx, depth))
        }
        "GeometryNodeInputRadius" => Some(ctx.prog.push(GeoInstr::FieldRadius)),
        "GeometryNodeSplineLength" => Some(ctx.prog.push(if out_name == "Point Count" {
            GeoInstr::SplinePointCount
        } else {
            GeoInstr::SplineLength
        })),
        "GeometryNodeSplineParameter" => {
            let kind = match out_name {
                "Length" => SplineParamKind::Length,
                "Index" => SplineParamKind::Index,
                _ => SplineParamKind::Factor,
            };
            Some(ctx.prog.push(GeoInstr::SplineParameter { kind }))
        }
        "GeometryNodeStoreNamedAttribute" => {
            let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let attr_name = match strings::input(scope.tree, node, "Name") {
                Ok(name) => name,
                Err(message) => return unsupported_operation(&message, node, scope, ctx),
            };
            let domain = parse_domain(node_prop_str(node, "domain", "POINT"));
            let ty = parse_attr_storage_type(node_prop_str(node, "data_type", "FLOAT"));
            let value = eval_geo_socket_in(node, "Value", 3, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::StoreNamedAttribute {
                geo,
                domain,
                selection,
                name: attr_name,
                value,
                ty,
            }))
        }
        _ => lower_capture_or_spatial_query_node(node, out_name, scope, ctx, depth),
    }
}

fn lower_capture_or_spatial_query_node(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "GeometryNodeRemoveAttribute" | "GeometryNodeRemoveNamedAttribute" => {
            let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let geo = collections::editable_input(geo, AttrDomainIr::Point, node, scope, ctx);
            let name = match strings::input(scope.tree, node, "Name") {
                Ok(name) => name,
                Err(message) => return unsupported_operation(&message, node, scope, ctx),
            };
            let wildcard = sockets::input(node, "Pattern Mode")
                .and_then(|s| s.default_value.as_ref())
                .and_then(SocketValue::as_str)
                .is_some_and(|mode| mode.eq_ignore_ascii_case("wildcard"));
            Some(ctx.prog.push(GeoInstr::RemoveNamedAttribute {
                geo,
                name,
                wildcard,
            }))
        }
        _ => lower_spatial_or_stat_query_node(node, out_name, scope, ctx, depth),
    }
}

fn lower_spatial_or_stat_query_node(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "GeometryNodeSampleIndex" => {
            let target_geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let domain = parse_domain(node_prop_str(node, "domain", "POINT"));
            let value_field = eval_geo_socket_in(node, "Value", 1, scope, ctx, depth + 1);
            let index_field = eval_geo_socket_in(node, "Index", 2, scope, ctx, depth + 1);
            Some(
                ctx.prog.push(GeoInstr::SampleIndex {
                    target_geo,
                    domain,
                    value_field,
                    index_field,
                    clamp: node
                        .properties
                        .get("clamp")
                        .is_some_and(SocketValue::as_bool),
                }),
            )
        }
        // Retain the earlier spelling for existing hand-authored graphs.
        "GeometryNodeAttributeDomainSize" | "GeometryNodeDomainSize" => {
            // Older graphs may omit the component and only specify the output.
            let source = node_prop_str(node, "component", "");
            let component = match (source, out_name) {
                ("CURVE", "Point Count") => DomainSizeComponent::CurvePointCount,
                ("POINTCLOUD", "Point Count") => DomainSizeComponent::CloudPointCount,
                ("" | "MESH", "Point Count") => DomainSizeComponent::PointCount,
                ("" | "MESH", "Edge Count") => DomainSizeComponent::EdgeCount,
                ("" | "MESH", "Face Count") => DomainSizeComponent::FaceCount,
                ("" | "MESH", "Face Corner Count") => DomainSizeComponent::CornerCount,
                ("" | "CURVE", "Spline Count") => DomainSizeComponent::SplineCount,
                ("" | "INSTANCES", "Instance Count") => DomainSizeComponent::InstanceCount,
                _ => {
                    ctx.diagnostics.push(CompilerDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        tree: scope.tree.name.clone(),
                        node: node.name.clone(),
                        bl_idname: node.bl_idname.clone(),
                        message: format!(
                            "unsupported Domain Size output `{out_name}` for component `{source}`"
                        ),
                    });
                    return Some(ctx.prog.push(GeoInstr::ConstInt(0)));
                }
            };
            let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::DomainSize { geo, component }))
        }
        "GeometryNodeAttributeStatistic" => {
            let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let domain = parse_domain(node_prop_str(node, "domain", "POINT"));
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let attribute = eval_geo_socket_in(node, "Attribute", 2, scope, ctx, depth + 1);
            let stat = match out_name {
                "Median" => StatisticKind::Median,
                "Sum" => StatisticKind::Sum,
                "Min" => StatisticKind::Min,
                "Max" => StatisticKind::Max,
                "Range" => StatisticKind::Range,
                "Standard Deviation" => StatisticKind::StdDev,
                "Variance" => StatisticKind::Variance,
                _ => StatisticKind::Mean,
            };
            let scalar = |attribute| GeoInstr::AttributeStatistic {
                geo,
                domain,
                selection,
                attribute,
                stat,
            };
            if node_prop_str(node, "data_type", "FLOAT") != "FLOAT_VECTOR" {
                return Some(ctx.prog.push(scalar(attribute)));
            }
            // Blender reduces each component of a vector on its own.
            let [x, y, z] = [0, 1, 2].map(|component| {
                let value = ctx.prog.push(GeoInstr::SeparateXyz {
                    vec: attribute,
                    component,
                });
                ctx.prog.push(scalar(value))
            });
            Some(ctx.prog.push(GeoInstr::CombineXyz {
                x,
                y,
                z,
                alpha: None,
            }))
        }
        _ => None,
    }
}

fn lower_mesh_primitive_or_op_node(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "GeometryNodeMeshCube" => {
            let size = eval_geo_socket_in(node, "Size", 0, scope, ctx, depth + 1);
            let vx = eval_geo_socket_in(node, "Vertices X", 1, scope, ctx, depth + 1);
            let vy = eval_geo_socket_in(node, "Vertices Y", 2, scope, ctx, depth + 1);
            let vz = eval_geo_socket_in(node, "Vertices Z", 3, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::MeshCube { size, vx, vy, vz }))
        }
        "GeometryNodeMeshGrid" => {
            let size_x = eval_geo_socket_in(node, "Size X", 0, scope, ctx, depth + 1);
            let size_y = eval_geo_socket_in(node, "Size Y", 1, scope, ctx, depth + 1);
            let vx = eval_geo_socket_in(node, "Vertices X", 2, scope, ctx, depth + 1);
            let vy = eval_geo_socket_in(node, "Vertices Y", 3, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::MeshGrid {
                size_x,
                size_y,
                vx,
                vy,
            }))
        }
        "GeometryNodeMeshCylinder" => {
            let vertices = eval_geo_socket_in(node, "Vertices", 0, scope, ctx, depth + 1);
            let side_segments = eval_geo_socket_in(node, "Side Segments", 1, scope, ctx, depth + 1);
            let radius = eval_geo_socket_in(node, "Radius", 3, scope, ctx, depth + 1);
            let depth_r = eval_geo_socket_in(node, "Depth", 4, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::MeshCylinder {
                vertices,
                side_segments,
                radius,
                depth: depth_r,
            }))
        }
        "GeometryNodeMeshCone" => {
            let vertices = eval_geo_socket_in(node, "Vertices", 0, scope, ctx, depth + 1);
            let side_segments = eval_geo_socket_in(node, "Side Segments", 1, scope, ctx, depth + 1);
            let radius_top = eval_geo_socket_in(node, "Radius Top", 3, scope, ctx, depth + 1);
            let radius_bottom = eval_geo_socket_in(node, "Radius Bottom", 4, scope, ctx, depth + 1);
            let depth_r = eval_geo_socket_in(node, "Depth", 5, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::MeshCone {
                vertices,
                side_segments,
                radius_top,
                radius_bottom,
                depth: depth_r,
            }))
        }
        "GeometryNodeMeshUVSphere" => {
            let segments = eval_geo_socket_in(node, "Segments", 0, scope, ctx, depth + 1);
            let rings = eval_geo_socket_in(node, "Rings", 1, scope, ctx, depth + 1);
            let radius = eval_geo_socket_in(node, "Radius", 2, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::MeshUvSphere {
                segments,
                rings,
                radius,
            }))
        }
        "GeometryNodeMeshIcoSphere" => {
            let radius = eval_geo_socket_in(node, "Radius", 0, scope, ctx, depth + 1);
            let subdivisions = eval_geo_socket_in(node, "Subdivisions", 1, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::MeshIcoSphere {
                radius,
                subdivisions,
            }))
        }
        "GeometryNodeMeshCircle" => {
            let vertices = eval_geo_socket_in(node, "Vertices", 0, scope, ctx, depth + 1);
            let radius = eval_geo_socket_in(node, "Radius", 1, scope, ctx, depth + 1);
            let fill_type =
                CircleFillType::from_blender_str(node_prop_str(node, "fill_type", "NONE"));
            Some(ctx.prog.push(GeoInstr::MeshCircle {
                vertices,
                radius,
                fill_type,
            }))
        }
        "GeometryNodeMeshLine" => {
            let count = eval_geo_socket_in(node, "Count", 0, scope, ctx, depth + 1);
            let start_location =
                eval_geo_socket_in(node, "Start Location", 2, scope, ctx, depth + 1);
            let end_points = node_prop_str(node, "mode", "OFFSET") == "END_POINTS";
            // In End Points mode Blender only relabels the `Offset` socket "End Location".
            let offset = match sockets::input(node, "End Location").filter(|_| end_points) {
                Some(end) => eval_geo_socket(node, end, scope, ctx, depth + 1),
                None => eval_geo_socket_in(node, "Offset", 3, scope, ctx, depth + 1),
            };
            Some(ctx.prog.push(GeoInstr::MeshLine {
                count,
                start_location,
                offset,
                end_points,
            }))
        }
        _ => lower_mesh_edit_node(node, out_name, scope, ctx, depth),
    }
}

fn lower_extrude(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    match out_name {
        "Top" => ctx.prog.push(GeoInstr::FieldNamedAttribute {
            name: "_extrude_top".to_string(),
            domain: Some(AttrDomainIr::Face),
            ty: AttrStorageType::Bool,
        }),
        "Side" => ctx.prog.push(GeoInstr::FieldNamedAttribute {
            name: "_extrude_side".to_string(),
            domain: Some(AttrDomainIr::Face),
            ty: AttrStorageType::Bool,
        }),
        _ => {
            let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let offset_scale = eval_geo_socket_in(node, "Offset Scale", 3, scope, ctx, depth + 1);
            let offset = eval_geo_socket_vec3_if_nonidentity(
                node,
                "Offset",
                [0.0; 3],
                scope,
                ctx,
                depth + 1,
            );
            ctx.prog.push(GeoInstr::ExtrudeMeshFaces {
                mesh,
                selection,
                offset,
                offset_scale,
            })
        }
    }
}

fn lower_mesh_edit_node(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "GeometryNodeSetPosition" => {
            let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let position = eval_geo_socket_optional(node, "Position", scope, ctx, depth + 1);
            let offset = eval_geo_socket_vec3_if_nonidentity(
                node,
                "Offset",
                [0.0, 0.0, 0.0],
                scope,
                ctx,
                depth + 1,
            );
            Some(ctx.prog.push(GeoInstr::SetPosition {
                geo,
                selection,
                position,
                offset,
            }))
        }
        "GeometryNodeTransform" => {
            let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let mode = sockets::input(node, "Mode")
                .and_then(|s| s.default_value.as_ref())
                .and_then(SocketValue::as_str)
                .unwrap_or("Components");
            if mode.eq_ignore_ascii_case("matrix") {
                let transform = eval_geo_socket_in(node, "Transform", 5, scope, ctx, depth + 1);
                Some(ctx.prog.push(GeoInstr::TransformGeometryMatrix {
                    mesh: geo,
                    transform,
                }))
            } else {
                let translation = eval_geo_socket_in(node, "Translation", 1, scope, ctx, depth + 1);
                let rotation = eval_geo_socket_in(node, "Rotation", 2, scope, ctx, depth + 1);
                let scale = eval_geo_socket_in(node, "Scale", 3, scope, ctx, depth + 1);
                Some(ctx.prog.push(GeoInstr::TransformGeometry {
                    geo,
                    translation,
                    rotation,
                    scale,
                }))
            }
        }
        "GeometryNodeExtrudeMesh" => Some(lower_extrude(node, out_name, scope, ctx, depth)),
        "GeometryNodeScaleElements" => Some(lower_scale_elements(node, scope, ctx, depth)),
        "GeometryNodeSubdivideMesh" => {
            let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
            let level = eval_geo_socket_in(node, "Level", 1, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::SubdivideMesh { mesh, level }))
        }
        "GeometryNodeTriangulate" => lower_triangulate(node, scope, ctx, depth),
        "GeometryNodeFlipFaces" => {
            let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::FlipFaces { mesh, selection }))
        }
        "GeometryNodeSetShadeSmooth" => {
            let mesh = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let shade_smooth = eval_geo_socket_in(node, "Shade Smooth", 2, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::SetShadeSmooth {
                mesh,
                selection,
                shade_smooth,
            }))
        }
        _ => lower_mesh_material_or_filter_node(node, out_name, scope, ctx, depth),
    }
}

fn lower_triangulate(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    use bevy_blender_nodes_core::QuadSplit;
    let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
    if !only_triangle_quad_faces(ctx, mesh) {
        return unsupported_operation(
            "Triangulate requires an input known to contain only triangles and quads",
            node,
            scope,
            ctx,
        );
    }
    let quad = sockets::input(node, "Quad Method");
    if quad.is_some_and(|s| has_incoming_link(scope.tree, &node.name, &s.identifier)) {
        return unsupported_operation("linked Quad Method", node, scope, ctx);
    }
    let method = match quad
        .and_then(|s| s.default_value.as_ref())
        .and_then(SocketValue::as_str)
        .unwrap_or("Shortest Diagonal")
    {
        "Shortest Diagonal" => QuadSplit::Shortest,
        "Longest Diagonal" => QuadSplit::Longest,
        "Fixed" => QuadSplit::Fixed,
        "Fixed Alternate" => QuadSplit::FixedAlternate,
        other => return unsupported_operation(other, node, scope, ctx),
    };
    let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
    Some(ctx.prog.push(GeoInstr::TriangulateMesh {
        mesh,
        selection,
        method,
    }))
}

fn only_triangle_quad_faces(ctx: &GeoLowerCtx<'_>, output: GeoReg) -> bool {
    let small_mesh = |m: &bevy_blender_nodes_ir::MeshIr| {
        m.face_offsets
            .windows(2)
            .all(|p| p[1].saturating_sub(p[0]) <= 4)
    };
    let mut pending = vec![output];
    let mut visited = BTreeSet::new();
    while let Some(reg) = pending.pop() {
        if !visited.insert(reg) {
            continue;
        }
        match &ctx.prog.instructions[reg.0 as usize] {
            GeoInstr::MeshGrid { .. }
            | GeoInstr::MeshCube { .. }
            | GeoInstr::MeshIcoSphere { .. }
            | GeoInstr::MeshUvSphere { .. }
            | GeoInstr::TriangulateMesh { .. }
            | GeoInstr::BoundingBoxMesh { .. } => {}
            GeoInstr::MeshOp(op) if op.is_tri_quad_only() => {}
            GeoInstr::InputGeometry if ctx.project.input_mesh.as_ref().is_none_or(small_mesh) => {}
            GeoInstr::ObjectInfoGeometry { object_name, .. }
                if ctx
                    .project
                    .referenced_meshes
                    .get(object_name)
                    .is_some_and(small_mesh) => {}
            GeoInstr::SetPosition { geo, .. }
            | GeoInstr::TransformGeometry { geo, .. }
            | GeoInstr::TransformGeometryMatrix { mesh: geo, .. }
            | GeoInstr::SortElements { geo, .. }
            | GeoInstr::RemoveNamedAttribute { geo, .. }
            | GeoInstr::RenameAttribute { geo, .. }
            | GeoInstr::SetId { geo, .. }
            | GeoInstr::ReplaceMaterial { geo, .. }
            | GeoInstr::StoreNamedAttribute { geo, .. }
            | GeoInstr::SetMaterialIndex { mesh: geo, .. }
            | GeoInstr::ScaleElements { mesh: geo, .. }
            | GeoInstr::FlipFaces { mesh: geo, .. }
            | GeoInstr::SetShadeSmooth { mesh: geo, .. } => pending.push(*geo),
            GeoInstr::SwitchGeometry {
                if_false, if_true, ..
            } => pending.extend([*if_false, *if_true]),
            GeoInstr::JoinGeometry { inputs }
            | GeoInstr::IndexSwitchGeometry {
                branches: inputs, ..
            } => pending.extend(inputs),
            _ => return false,
        }
    }
    true
}

fn lower_sort_elements(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
    let domain = parse_domain(node_prop_str(node, "domain", "POINT"));
    let geo = collections::editable_input(geo, domain, node, scope, ctx);
    let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
    let group = eval_geo_socket_in(node, "Group ID", 2, scope, ctx, depth + 1);
    let weight = eval_geo_socket_in(node, "Sort Weight", 3, scope, ctx, depth + 1);
    ctx.prog.push(GeoInstr::SortElements {
        geo,
        domain,
        selection,
        group,
        weight,
    })
}

fn lower_mesh_material_or_filter_node(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "GeometryNodeSetMaterialIndex" => {
            let mesh = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let material_index =
                eval_geo_socket_in(node, "Material Index", 2, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::SetMaterialIndex {
                mesh,
                selection,
                material_index,
            }))
        }
        "GeometryNodeSetMaterial" => {
            let mesh = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let idx = fields_attrs::set_material_slot(node, scope, ctx);
            let material_index = ctx.prog.push(GeoInstr::ConstInt(idx));
            Some(ctx.prog.push(GeoInstr::SetMaterialIndex {
                mesh,
                selection,
                material_index,
            }))
        }
        "GeometryNodeSortElements" => Some(lower_sort_elements(node, scope, ctx, depth)),
        "GeometryNodeDeleteGeometry" => {
            let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let domain = parse_domain(node_prop_str(node, "domain", "POINT"));
            let mode = match node_prop_str(node, "mode", "ALL") {
                "EDGE_FACE" => DeleteMode::EdgeFace,
                "ONLY_FACE" => DeleteMode::OnlyFace,
                _ => DeleteMode::All,
            };
            let selection = eval_geo_socket_in(node, "Selection", 1, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::DeleteGeometry {
                geo,
                domain,
                mode,
                selection,
            }))
        }
        "GeometryNodeSeparateGeometry" => {
            let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let domain = parse_domain(node_prop_str(node, "domain", "POINT"));
            let selection = eval_geo_socket_in(node, "Selection", 1, scope, ctx, depth + 1);
            let inverted = out_name == "Inverted";
            Some(ctx.prog.push(GeoInstr::SeparateGeometry {
                geo,
                domain,
                selection,
                inverted,
            }))
        }
        _ => lower_join_or_bounds_node(node, out_name, scope, ctx, depth),
    }
}

fn lower_join_or_bounds_node(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "GeometryNodeJoinGeometry" | "GeometryNodeGeometryToInstance" => {
            let mut incoming: Vec<_> = scope
                .tree
                .links
                .iter()
                .filter(|l| l.to_node == node.name)
                .collect();
            incoming.sort_by_key(|l| l.multi_input_sort_id);
            let mut inputs = Vec::with_capacity(incoming.len());
            for link in incoming {
                inputs.push(eval_geo_node_out(
                    &link.from_node,
                    &link.from_socket,
                    scope,
                    ctx,
                    depth + 1,
                ));
            }
            Some(
                ctx.prog
                    .push(if node.bl_idname == "GeometryNodeGeometryToInstance" {
                        GeoInstr::GeometryToInstance { inputs }
                    } else {
                        GeoInstr::JoinGeometry { inputs }
                    }),
            )
        }
        "GeometryNodeBoundBox" | "GeometryNodeBoundingBox" => {
            let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let use_radius = if sockets::input(node, "Use Radius").is_some() {
                eval_geo_socket_in(node, "Use Radius", 0, scope, ctx, depth + 1)
            } else {
                ctx.prog.push(GeoInstr::ConstBool(
                    node.bl_idname == "GeometryNodeBoundBox",
                ))
            };
            let instr = match out_name {
                "Min" | "Max" => GeoInstr::BoundingBoxBound {
                    geo,
                    use_radius,
                    is_max: out_name == "Max",
                },
                _ => GeoInstr::BoundingBoxMesh {
                    geo: collections::editable_input(geo, AttrDomainIr::Point, node, scope, ctx),
                    use_radius,
                },
            };
            Some(ctx.prog.push(instr))
        }
        _ => None,
    }
}

fn lower_curve_node(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "GeometryNodeCurvePrimitiveLine" => {
            let start = eval_geo_socket_in(node, "Start", 0, scope, ctx, depth + 1);
            let end = eval_geo_socket_in(node, "End", 1, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::CurveLine { start, end }))
        }
        "GeometryNodeCurvePrimitiveCircle" => {
            let resolution = eval_geo_socket_in(node, "Resolution", 0, scope, ctx, depth + 1);
            let radius = eval_geo_socket_in(node, "Radius", 4, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::CurveCircle { resolution, radius }))
        }
        "GeometryNodeCurveArc" => arc_star::arc(node, out_name, scope, ctx, depth + 1),
        "GeometryNodeCurveStar" => Some(arc_star::star(node, out_name, scope, ctx, depth + 1)),
        "GeometryNodeCurvePrimitiveQuadrilateral" => {
            let width = eval_geo_socket_in(node, "Width", 0, scope, ctx, depth + 1);
            let height = eval_geo_socket_in(node, "Height", 1, scope, ctx, depth + 1);
            Some(
                ctx.prog
                    .push(GeoInstr::CurveQuadrilateral { width, height }),
            )
        }
        "GeometryNodeCurveSpiral" => {
            let resolution = eval_geo_socket_in(node, "Resolution", 0, scope, ctx, depth + 1);
            let rotations = eval_geo_socket_in(node, "Rotations", 1, scope, ctx, depth + 1);
            let start_radius = eval_geo_socket_in(node, "Start Radius", 2, scope, ctx, depth + 1);
            let end_radius = eval_geo_socket_in(node, "End Radius", 3, scope, ctx, depth + 1);
            let height = eval_geo_socket_in(node, "Height", 4, scope, ctx, depth + 1);
            let reverse = sockets::input(node, "Reverse")
                .and_then(|s| s.default_value.as_ref())
                .is_some_and(SocketValue::as_bool);
            Some(ctx.prog.push(GeoInstr::CurveSpiral {
                resolution,
                rotations,
                start_radius,
                end_radius,
                height,
                reverse,
            }))
        }
        "GeometryNodeCurveQuadraticBezier" => {
            let resolution = eval_geo_socket_in(node, "Resolution", 0, scope, ctx, depth + 1);
            let start = eval_geo_socket_in(node, "Start", 1, scope, ctx, depth + 1);
            let middle = eval_geo_socket_in(node, "Middle", 2, scope, ctx, depth + 1);
            let end = eval_geo_socket_in(node, "End", 3, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::CurveQuadraticBezier {
                resolution,
                start,
                middle,
                end,
            }))
        }
        "GeometryNodeCurvePrimitiveBezierSegment" => {
            let resolution = eval_geo_socket_in(node, "Resolution", 0, scope, ctx, depth + 1);
            let start = eval_geo_socket_in(node, "Start", 1, scope, ctx, depth + 1);
            let start_handle = eval_geo_socket_in(node, "Start Handle", 2, scope, ctx, depth + 1);
            let end_handle = eval_geo_socket_in(node, "End Handle", 3, scope, ctx, depth + 1);
            let end = eval_geo_socket_in(node, "End", 4, scope, ctx, depth + 1);
            let offset_handles = node_prop_str(node, "mode", "POSITION") == "OFFSET";
            Some(ctx.prog.push(GeoInstr::CurveBezierSegment {
                resolution,
                start,
                start_handle,
                end_handle,
                end,
                offset_handles,
            }))
        }
        _ => lower_curve_edit_or_sweep_node(node, out_name, scope, ctx, depth),
    }
}

fn lower_curve_edit_or_sweep_node(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "GeometryNodeResampleCurve" => {
            let curves = eval_geo_socket_in(node, "Curve", 0, scope, ctx, depth + 1);
            let mode_name = sockets::input(node, "Mode")
                .and_then(|socket| socket.default_value.as_ref())
                .and_then(SocketValue::as_str)
                .unwrap_or_else(|| node_prop_str(node, "mode", "COUNT"));
            let mode = match mode_name {
                "Length" | "LENGTH" => CurveResampleMode::Length,
                "Evaluated" | "EVALUATED" => CurveResampleMode::Evaluated,
                "Count" | "COUNT" => CurveResampleMode::Count,
                _ => return unsupported_operation(mode_name, node, scope, ctx),
            };
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let keep_last_segment = node
                .properties
                .get("keep_last_segment")
                .is_none_or(SocketValue::as_bool);
            // Disabled inputs can retain links to unrelated graphs in Blender.
            let count =
                if mode == CurveResampleMode::Count && sockets::input(node, "Count").is_some() {
                    eval_geo_socket_in(node, "Count", 3, scope, ctx, depth + 1)
                } else {
                    ctx.prog.push(GeoInstr::ConstInt(10))
                };
            let length =
                if mode == CurveResampleMode::Length && sockets::input(node, "Length").is_some() {
                    eval_geo_socket_in(node, "Length", 4, scope, ctx, depth + 1)
                } else {
                    ctx.prog.push(GeoInstr::ConstFloat(0.1))
                };
            Some(ctx.prog.push(GeoInstr::ResampleCurve {
                curves,
                selection,
                keep_last_segment,
                mode,
                count,
                length,
            }))
        }
        "GeometryNodeSampleCurve" => {
            let curves = eval_geo_socket_in(node, "Curves", 0, scope, ctx, depth + 1);
            let use_length = node_prop_str(node, "mode", "FACTOR") == "LENGTH";
            let param = if use_length {
                eval_geo_socket_in(node, "Length", 3, scope, ctx, depth + 1)
            } else {
                eval_geo_socket_in(node, "Factor", 2, scope, ctx, depth + 1)
            };
            let curve_index = eval_geo_socket_in(node, "Curve Index", 4, scope, ctx, depth + 1);
            let output = match out_name {
                "Tangent" => SampleCurveOutput::Tangent,
                "Normal" => SampleCurveOutput::Normal,
                "Value" => {
                    let value = eval_geo_socket_in(node, "Value", 1, scope, ctx, depth + 1);
                    match ctx.prog.instructions[value.0 as usize] {
                        GeoInstr::FieldRadius => SampleCurveOutput::Radius,
                        _ => {
                            return unsupported_operation(
                                "Sample Curve Value other than Radius",
                                node,
                                scope,
                                ctx,
                            );
                        }
                    }
                }
                _ => SampleCurveOutput::Position,
            };
            Some(ctx.prog.push(GeoInstr::SampleCurve {
                curves,
                param,
                use_length,
                use_all_curves: false,
                curve_index,
                output,
            }))
        }
        "GeometryNodeCurveLength" => {
            let curves = eval_geo_socket_in(node, "Curve", 0, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::CurveLength { curves }))
        }
        _ => lower_curve_trim_or_sweep_node(node, out_name, scope, ctx, depth),
    }
}

fn lower_curve_trim_or_sweep_node(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "GeometryNodeTrimCurve"
        | "GeometryNodeReverseCurve"
        | "GeometryNodeSetSplineCyclic"
        | "GeometryNodeSetSplineResolution"
        | "GeometryNodeSetCurveRadius"
        | "GeometryNodeSetCurveTilt" => {
            let curves = eval_geo_socket_in(node, "Curve", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let mut field =
                |name, index| eval_geo_socket_in(node, name, index, scope, ctx, depth + 1);
            let edit = match node.bl_idname.as_str() {
                "GeometryNodeTrimCurve" => {
                    let use_length = node_prop_str(node, "mode", "FACTOR") == "LENGTH";
                    let (start, end) = if use_length && sockets::input(node, "Start_001").is_some()
                    {
                        (field("Start_001", 4), field("End_001", 5))
                    } else {
                        (field("Start", 2), field("End", 3))
                    };
                    GeoInstr::TrimCurve {
                        curves,
                        selection,
                        use_length,
                        start,
                        end,
                    }
                }
                "GeometryNodeReverseCurve" => GeoInstr::ReverseCurve { curves, selection },
                "GeometryNodeSetSplineCyclic" => GeoInstr::SetSplineCyclic {
                    curves,
                    selection,
                    cyclic: field("Cyclic", 2),
                },
                "GeometryNodeSetSplineResolution" => GeoInstr::SetSplineResolution {
                    curves,
                    selection,
                    resolution: field("Resolution", 2),
                },
                "GeometryNodeSetCurveRadius" => GeoInstr::SetCurveRadius {
                    curves,
                    selection,
                    radius: field("Radius", 2),
                },
                _ => GeoInstr::SetCurveTilt {
                    curves,
                    selection,
                    tilt: field("Tilt", 2),
                },
            };
            Some(ctx.prog.push(edit))
        }
        _ => lower_curve_conversion_node(node, out_name, scope, ctx, depth),
    }
}

fn lower_curve_conversion_node(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "GeometryNodeCurveToMesh" => {
            let curves = eval_geo_socket_in(node, "Curve", 0, scope, ctx, depth + 1);
            let profile_curve =
                eval_geo_socket_optional(node, "Profile Curve", scope, ctx, depth + 1);
            let scale = if sockets::input(node, "Scale").is_some() {
                eval_geo_socket_in(node, "Scale", 2, scope, ctx, depth + 1)
            } else {
                ctx.prog.push(GeoInstr::ConstFloat(1.0))
            };
            let fill_caps = sockets::input(node, "Fill Caps")
                .and_then(|s| s.default_value.as_ref())
                .is_some_and(SocketValue::as_bool);
            Some(ctx.prog.push(GeoInstr::CurveToMesh {
                curves,
                profile_curve,
                scale,
                fill_caps,
            }))
        }
        "GeometryNodeCurveToPoints" => match out_name {
            "Tangent" => Some(ctx.prog.push(GeoInstr::FieldNamedAttribute {
                name: "tangent".to_string(),
                domain: Some(AttrDomainIr::Point),
                ty: AttrStorageType::Vec3,
            })),
            "Normal" => Some(ctx.prog.push(GeoInstr::FieldNamedAttribute {
                name: "normal".to_string(),
                domain: Some(AttrDomainIr::Point),
                ty: AttrStorageType::Vec3,
            })),
            "Rotation" => Some(ctx.prog.push(GeoInstr::FieldNamedAttribute {
                name: "rotation".to_string(),
                domain: Some(AttrDomainIr::Point),
                ty: AttrStorageType::Vec3,
            })),
            _ => {
                let curves = eval_geo_socket_in(node, "Curve", 0, scope, ctx, depth + 1);
                let mode = match node_prop_str(node, "mode", "COUNT") {
                    "LENGTH" => CurveResampleMode::Length,
                    "EVALUATED" => CurveResampleMode::Evaluated,
                    _ => CurveResampleMode::Count,
                };
                let count = eval_geo_socket_in(node, "Count", 1, scope, ctx, depth + 1);
                let length = eval_geo_socket_in(node, "Length", 2, scope, ctx, depth + 1);
                Some(ctx.prog.push(GeoInstr::CurveToPoints {
                    curves,
                    mode,
                    count,
                    length,
                }))
            }
        },
        _ => None,
    }
}

fn lower_instance_or_point_node(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "GeometryNodeSeparateComponents" => {
            let component = match out_name {
                "Mesh" => GeometryComponent::Mesh,
                "Point Cloud" => GeometryComponent::PointCloud,
                "Curve" => GeometryComponent::Curve,
                "Instances" => GeometryComponent::Instances,
                _ => return None,
            };
            let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            Some(
                ctx.prog
                    .push(GeoInstr::SeparateComponents { geo, component }),
            )
        }
        "GeometryNodePointsToVertices" => {
            let points = eval_geo_socket_in(node, "Points", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            Some(
                ctx.prog
                    .push(GeoInstr::PointsToVertices { points, selection }),
            )
        }
        "GeometryNodeInstancesToPoints" | "GeometryNodeSetPointRadius" => {
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let radius = eval_geo_socket_in(node, "Radius", 2, scope, ctx, depth + 1);
            let instr = if node.bl_idname == "GeometryNodeSetPointRadius" {
                let points = eval_geo_socket_in(node, "Points", 0, scope, ctx, depth + 1);
                GeoInstr::SetPointRadius {
                    points,
                    selection,
                    radius,
                }
            } else {
                let instances = eval_geo_socket_in(node, "Instances", 0, scope, ctx, depth + 1);
                let position = eval_geo_socket_optional(node, "Position", scope, ctx, depth + 1);
                GeoInstr::InstancesToPoints {
                    instances,
                    selection,
                    position,
                    radius,
                }
            };
            Some(ctx.prog.push(instr))
        }
        "GeometryNodePoints" => {
            let count = eval_geo_socket_in(node, "Count", 0, scope, ctx, depth + 1);
            let position = eval_geo_socket_in(node, "Position", 1, scope, ctx, depth + 1);
            let radius = eval_geo_socket_in(node, "Radius", 2, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::PointsPrimitive {
                count,
                position,
                radius,
            }))
        }
        "GeometryNodeMeshToPoints" => {
            let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
            let domain = parse_domain(node_prop_str(node, "mode", "VERTICES"));
            let mesh = collections::editable_input(mesh, domain, node, scope, ctx);
            let radius = eval_geo_socket_in(node, "Radius", 3, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let position = eval_geo_socket_optional(node, "Position", scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::MeshToPoints {
                mesh,
                domain,
                selection,
                position,
                radius,
            }))
        }
        "GeometryNodeDistributePointsOnFaces" => {
            Some(lower_distribute_points(node, out_name, scope, ctx, depth))
        }
        _ => lower_instance_transform_node(node, scope, ctx, depth),
    }
}

fn lower_distribute_points(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    // Blender stores Normal and Rotation as anonymous attributes, invisible to artists.
    let normal_attr = format!("\0distribute_normal_{}", node.name);
    let rotation_attr = format!("\0distribute_rotation_{}", node.name);
    match out_name {
        "Normal" => ctx.prog.push(GeoInstr::FieldNamedAttribute {
            name: normal_attr,
            domain: Some(AttrDomainIr::Point),
            ty: AttrStorageType::Vec3,
        }),
        "Rotation" => ctx.prog.push(GeoInstr::FieldNamedAttribute {
            name: rotation_attr,
            domain: Some(AttrDomainIr::Point),
            ty: AttrStorageType::Vec3,
        }),
        _ => {
            let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let poisson_disk = node_prop_str(node, "distribute_method", "RANDOM") == "POISSON";
            let weight = if poisson_disk {
                eval_geo_socket_in(node, "Density Factor", 5, scope, ctx, depth + 1)
            } else {
                eval_geo_socket_in(node, "Density", 4, scope, ctx, depth + 1)
            };
            let density_max = eval_geo_socket_in(node, "Density Max", 3, scope, ctx, depth + 1);
            let distance_min = eval_geo_socket_in(node, "Distance Min", 2, scope, ctx, depth + 1);
            let seed = eval_geo_socket_in(node, "Seed", 6, scope, ctx, depth + 1);
            let legacy_normal = node
                .properties
                .get("use_legacy_normal")
                .is_some_and(SocketValue::as_bool);
            ctx.prog.push(GeoInstr::DistributePointsOnFaces {
                mesh,
                selection,
                weight,
                density_max,
                distance_min,
                seed,
                poisson_disk,
                legacy_normal,
                normal_attr,
                rotation_attr,
            })
        }
    }
}

fn lower_instance_transform_node(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "GeometryNodeInstanceOnPoints" => {
            let points = eval_geo_socket_in(node, "Points", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let instance = eval_geo_socket_optional(node, "Instance", scope, ctx, depth + 1);
            let pick_instance = sockets::input(node, "Pick Instance")
                .and_then(|s| s.default_value.as_ref())
                .is_some_and(SocketValue::as_bool);
            // Blender's `Instance Index` defaults to the implicit Index field when unlinked
            // (`NODE_DEFAULT_INPUT_ID_INDEX_FIELD`), not to the socket's hidden value.
            let instance_index = match sockets::input(node, "Instance Index") {
                Some(sock) if has_incoming_link(scope.tree, &node.name, &sock.identifier) => {
                    Some(eval_geo_socket(node, sock, scope, ctx, depth + 1))
                }
                Some(_) if pick_instance => Some(ctx.prog.push(GeoInstr::FieldIndex)),
                _ => None,
            };
            let rotation = eval_geo_socket_vec3_if_nonidentity(
                node,
                "Rotation",
                [0.0, 0.0, 0.0],
                scope,
                ctx,
                depth + 1,
            );
            let scale = eval_geo_socket_vec3_if_nonidentity(
                node,
                "Scale",
                [1.0, 1.0, 1.0],
                scope,
                ctx,
                depth + 1,
            );
            Some(ctx.prog.push(GeoInstr::InstanceOnPoints {
                points,
                instance,
                selection,
                pick_instance,
                instance_index,
                rotation,
                scale,
            }))
        }
        "GeometryNodeTranslateInstances" => {
            let instances = eval_geo_socket_in(node, "Instances", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let translation = eval_geo_socket_in(node, "Translation", 2, scope, ctx, depth + 1);
            let local_space = sockets::input(node, "Local Space")
                .and_then(|s| s.default_value.as_ref())
                .is_none_or(SocketValue::as_bool);
            Some(ctx.prog.push(GeoInstr::TranslateInstances {
                instances,
                selection,
                translation,
                local_space,
            }))
        }
        "GeometryNodeRotateInstances" => {
            let instances = eval_geo_socket_in(node, "Instances", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let rotation = eval_geo_socket_in(node, "Rotation", 2, scope, ctx, depth + 1);
            let pivot = eval_instance_origin(node, "Pivot Point", scope, ctx, depth);
            let local_space = sockets::input(node, "Local Space")
                .and_then(|s| s.default_value.as_ref())
                .is_none_or(SocketValue::as_bool);
            Some(ctx.prog.push(GeoInstr::RotateInstances {
                instances,
                selection,
                rotation,
                pivot,
                local_space,
            }))
        }
        "GeometryNodeScaleInstances" => {
            let instances = eval_geo_socket_in(node, "Instances", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let scale = eval_geo_socket_in(node, "Scale", 2, scope, ctx, depth + 1);
            let center = eval_instance_origin(node, "Center", scope, ctx, depth);
            let local_space = sockets::input(node, "Local Space")
                .and_then(|s| s.default_value.as_ref())
                .is_none_or(SocketValue::as_bool);
            Some(ctx.prog.push(GeoInstr::ScaleInstances {
                instances,
                selection,
                scale,
                center,
                local_space,
            }))
        }
        "GeometryNodeRealizeInstances" => Some(lower_realize_instances(node, scope, ctx, depth)),
        _ => None,
    }
}

fn lower_realize_instances(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
    let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
    if selection.is_some_and(|s| {
        matches!(
            ctx.prog.instructions[s.0 as usize],
            GeoInstr::ConstBool(false)
        )
    }) {
        return geo;
    }

    // Older exports have neither Realize All nor Depth. Don't visit a disabled
    // Depth input when the node is unconditionally realizing all levels.
    let all = sockets::input(node, "Realize All")
        .map(|s| eval_geo_socket(node, s, scope, ctx, depth + 1));
    let (realize_all, limit) = match all {
        None => (None, None),
        Some(r)
            if matches!(
                ctx.prog.instructions[r.0 as usize],
                GeoInstr::ConstBool(true)
            ) =>
        {
            (None, None)
        }
        Some(r) => {
            let Some(socket) = sockets::input(node, "Depth") else {
                ctx.diagnostics.push(CompilerDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    tree: scope.tree.name.clone(),
                    node: node.name.clone(),
                    bl_idname: node.bl_idname.clone(),
                    message: "depth-limited Realize Instances requires a Depth input".into(),
                });
                return geo;
            };
            let limit = eval_geo_socket(node, socket, scope, ctx, depth + 1);
            let dynamic = !matches!(
                ctx.prog.instructions[r.0 as usize],
                GeoInstr::ConstBool(false)
            );
            if !dynamic
                && matches!(ctx.prog.instructions[limit.0 as usize], GeoInstr::ConstInt(n) if n <= 0)
            {
                return geo;
            }
            (dynamic.then_some(r), Some(limit))
        }
    };
    let result = ctx.prog.push(GeoInstr::RealizeInstances {
        geo,
        selection,
        realize_all,
        depth: limit,
    });
    collections::record_read(result, node, scope, ctx);
    result
}

fn lower_math_or_rotation_node(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "GeometryNodeMenuSwitch" => lower_menu_switch(node, out_name, scope, ctx, depth),
        "ShaderNodeMath" => {
            let op_str = node_prop_str(node, "operation", "ADD");
            let Some(op) = BlenderMathOp::from_blender_str(op_str) else {
                ctx.diagnostics.push(CompilerDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    tree: scope.tree.name.clone(),
                    node: node.name.clone(),
                    bl_idname: node.bl_idname.clone(),
                    message: format!("unsupported ShaderNodeMath operation `{op_str}`"),
                });
                return Some(ctx.prog.push(GeoInstr::ConstFloat(0.0)));
            };
            let clamp = node
                .properties
                .get("use_clamp")
                .is_some_and(SocketValue::as_bool);
            let a = eval_geo_idx(node, 0, scope, ctx, depth + 1);
            let b = eval_geo_idx(node, 1, scope, ctx, depth + 1);
            let c = eval_geo_idx(node, 2, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::Math { op, a, b, c, clamp }))
        }
        "FunctionNodeBooleanMath" => {
            let op_str = node_prop_str(node, "operation", "AND");
            let op = BooleanMathOp::from_blender_str(op_str)
                .or_else(|| unsupported_operation(op_str, node, scope, ctx))?;
            let a = eval_geo_idx(node, 0, scope, ctx, depth + 1);
            let b = eval_geo_idx(node, 1, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::BooleanMath { op, a, b }))
        }
        "FunctionNodeIntegerMath" => lower_integer_math(node, scope, ctx, depth),
        "FunctionNodeFloatToInt" => {
            let rule = match node_prop_str(node, "rounding_mode", "ROUND") {
                "ROUND" => IntegerRounding::Round,
                "FLOOR" => IntegerRounding::Floor,
                "CEILING" => IntegerRounding::Ceil,
                "TRUNCATE" => IntegerRounding::Truncate,
                mode => return unsupported_operation(mode, node, scope, ctx),
            };
            let input = eval_geo_socket_in(node, "Float", 0, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::FloatToInt(input, rule)))
        }
        "FunctionNodeBitMath" => compare::bits(node, scope, ctx, depth + 1),
        "FunctionNodeCompare" => compare::compare(node, scope, ctx, depth + 1),
        "ShaderNodeMapRange" => {
            let map = match crate::map_range::MapRange::parse(node) {
                Ok(map) => map,
                Err(mode) => return unsupported_operation(mode, node, scope, ctx),
            };
            let inputs =
                map.inputs(|id, index| eval_geo_socket_in(node, id, index, scope, ctx, depth + 1));
            Some(map.geometry(inputs, ctx.prog))
        }
        "ShaderNodeClamp" => {
            let value = eval_geo_socket_in(node, "Value", 0, scope, ctx, depth + 1);
            let min = eval_geo_socket_in(node, "Min", 1, scope, ctx, depth + 1);
            let max = eval_geo_socket_in(node, "Max", 2, scope, ctx, depth + 1);
            let range_mode = node_prop_str(node, "clamp_type", "MINMAX") == "RANGE";
            Some(ctx.prog.push(GeoInstr::ClampScalar {
                value,
                min,
                max,
                range_mode,
            }))
        }
        _ => lower_mix_or_ramp_node(node, out_name, scope, ctx, depth)
            .or_else(|| lower_vector_and_rotation_node(node, out_name, scope, ctx, depth)),
    }
}

fn lower_scale_elements(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let mesh = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
    let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
    let scale = eval_geo_socket_in(node, "Scale", 2, scope, ctx, depth + 1);
    // An unlinked Center is Blender's implicit Position field: the element's own center.
    let center = sockets::input(node, "Center")
        .filter(|s| has_incoming_link(scope.tree, &node.name, &s.identifier))
        .map(|s| eval_geo_socket(node, s, scope, ctx, depth + 1));
    let axis =
        options::scale_elements_single_axis(node).then(|| match sockets::input(node, "Axis") {
            Some(s) => eval_geo_socket(node, s, scope, ctx, depth + 1),
            None => ctx.prog.push(GeoInstr::ConstVec3([1.0, 0.0, 0.0])),
        });
    ctx.prog.push(GeoInstr::ScaleElements {
        mesh,
        edges: node_prop_str(node, "domain", "FACE") == "EDGE",
        selection,
        scale,
        center,
        axis,
    })
}

/// Pivot or center field of Rotate and Scale Instances; `None` when it is the origin.
fn eval_instance_origin(
    node: &GraphNodeIr,
    name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let socket = sockets::input(node, name)?;
    let at_origin = !has_incoming_link(scope.tree, &node.name, &socket.identifier)
        && socket
            .default_value
            .as_ref()
            .is_none_or(|v| bevy_math::Vec3::from_array(v.as_vec3()) == bevy_math::Vec3::ZERO);
    (!at_origin).then(|| eval_geo_socket(node, socket, scope, ctx, depth + 1))
}

fn lower_menu_switch(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match sockets::selected_menu_item(node, &scope.tree.nodes, &scope.tree.links) {
        Ok(item) => {
            if out_name == "Output" {
                Some(eval_geo_socket(node, item, scope, ctx, depth + 1))
            } else if node.dynamic_items.iter().any(|i| i.identifier == out_name) {
                Some(
                    ctx.prog
                        .push(GeoInstr::ConstBool(item.identifier == out_name)),
                )
            } else {
                unsupported_operation(out_name, node, scope, ctx)
            }
        }
        Err(message) => {
            matrices_utils::lower_dynamic_menu_switch(node, out_name, scope, ctx, depth)
                .or_else(|| unsupported_operation(message, node, scope, ctx))
        }
    }
}

fn lower_integer_math(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let op_str = node_prop_str(node, "operation", "ADD");
    let a = eval_geo_idx(node, 0, scope, ctx, depth + 1);
    let b = eval_geo_idx(node, 1, scope, ctx, depth + 1);
    let c = eval_geo_idx(node, 2, scope, ctx, depth + 1);
    if op_str == "MULTIPLY_ADD" {
        // Both backends already implement wrapping integer multiply and add.
        let product = ctx.prog.push(GeoInstr::IntegerMath {
            op: IntegerMathOp::Multiply,
            a,
            b,
            c,
        });
        return Some(ctx.prog.push(GeoInstr::IntegerMath {
            op: IntegerMathOp::Add,
            a: product,
            b: c,
            c,
        }));
    }
    let op = IntegerMathOp::from_blender_str(op_str)
        .or_else(|| unsupported_operation(op_str, node, scope, ctx))?;
    Some(ctx.prog.push(GeoInstr::IntegerMath { op, a, b, c }))
}

/// Reports `message` as an error on `node`.
pub(super) fn node_error(
    message: String,
    node: &GraphNodeIr,
    scope: &TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) {
    ctx.diagnostics.push(CompilerDiagnostic {
        severity: DiagnosticSeverity::Error,
        tree: scope.tree.name.clone(),
        node: node.name.clone(),
        bl_idname: node.bl_idname.clone(),
        message,
    });
}

pub(super) fn unsupported_operation<T>(
    op: &str,
    node: &GraphNodeIr,
    scope: &TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) -> Option<T> {
    node_error(format!("unsupported operation {op:?}"), node, scope, ctx);
    None
}

fn lower_mix_or_ramp_node(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "ShaderNodeMix" | "ShaderNodeMixRGB" => {
            use crate::mix::{Mix, MixKind};
            let mix = match Mix::parse(node) {
                Ok(mix) => mix,
                Err(message) => {
                    ctx.diagnostics.push(CompilerDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        tree: scope.tree.name.clone(),
                        node: node.name.clone(),
                        bl_idname: node.bl_idname.clone(),
                        message,
                    });
                    return Some(ctx.prog.push(GeoInstr::ConstVec3([0.0; 3])));
                }
            };
            let [fac, first, second] = mix.ports;
            let factor = eval_geo_socket_in(node, fac, 0, scope, ctx, depth + 1);
            let a = eval_geo_socket_in(node, first, 1, scope, ctx, depth + 1);
            let b = eval_geo_socket_in(node, second, 2, scope, ctx, depth + 1);
            let clamp_factor = mix.clamp_factor;
            Some(ctx.prog.push(match mix.kind {
                MixKind::Float => GeoInstr::MixFloat {
                    factor,
                    a,
                    b,
                    clamp_factor,
                },
                MixKind::Rotation => GeoInstr::MixRotation {
                    factor,
                    a,
                    b,
                    clamp_factor,
                },
                MixKind::VectorFactor => GeoInstr::MixVector {
                    factor,
                    a,
                    b,
                    clamp_factor,
                },
                MixKind::Vector | MixKind::Color(_) => GeoInstr::MixVec3 {
                    factor,
                    a,
                    b,
                    clamp_factor,
                    mode: if let MixKind::Color(mode) = mix.kind {
                        mode
                    } else {
                        ColorBlendMode::Mix
                    },
                    clamp_result: mix.clamp_result,
                    color: matches!(mix.kind, MixKind::Color(_)),
                },
            }))
        }
        "ShaderNodeValToRGB" => {
            let factor = eval_geo_socket_in(node, "Fac", 0, scope, ctx, depth + 1);
            let ramp = node.color_ramp.clone().unwrap_or_else(|| ColorRampIr {
                interpolation: "LINEAR".to_string(),
                stops: Vec::new(),
            });
            Some(lower_color_ramp(
                factor,
                ramp,
                out_name == "Alpha",
                ctx.prog,
            ))
        }
        "ShaderNodeGamma" => {
            let color = eval_geo_socket_in(node, "Color", 0, scope, ctx, depth + 1);
            let gamma = eval_geo_socket_in(node, "Gamma", 1, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::Gamma { color, gamma }))
        }
        "ShaderNodeFloatCurve" | "ShaderNodeRGBCurve" | "ShaderNodeVectorCurve" => {
            use crate::curves::CurveBuilder;
            let (fac, input) = match node.bl_idname.as_str() {
                "ShaderNodeFloatCurve" => ("Factor", "Value"),
                "ShaderNodeVectorCurve" => ("Fac", "Vector"),
                _ => ("Fac", "Color"),
            };
            let factor = eval_geo_socket_in(node, fac, 0, scope, ctx, depth + 1);
            let value = eval_geo_socket_in(node, input, 1, scope, ctx, depth + 1);
            Some(
                ctx.prog
                    .lower_curves(node, factor, value)
                    .unwrap_or_else(|message| {
                        ctx.diagnostics.push(CompilerDiagnostic {
                            severity: DiagnosticSeverity::Error,
                            tree: scope.tree.name.clone(),
                            node: node.name.clone(),
                            bl_idname: node.bl_idname.clone(),
                            message,
                        });
                        value
                    }),
            )
        }
        _ => None,
    }
}

fn lower_vector_and_rotation_node(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "ShaderNodeVectorMath" => {
            let op_str = node_prop_str(node, "operation", "ADD");
            let Some(op) = BlenderVecMathOp::from_blender_str(op_str) else {
                ctx.diagnostics.push(CompilerDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    tree: scope.tree.name.clone(),
                    node: node.name.clone(),
                    bl_idname: node.bl_idname.clone(),
                    message: format!("unsupported ShaderNodeVectorMath operation `{op_str}`"),
                });
                return Some(ctx.prog.push(GeoInstr::ConstVec3([0.0; 3])));
            };
            let a = eval_geo_idx(node, 0, scope, ctx, depth + 1);
            let b = eval_geo_idx(node, 1, scope, ctx, depth + 1);
            let c = eval_geo_idx(node, 2, scope, ctx, depth + 1);
            let scale = eval_geo_socket_in(node, "Scale", 3, scope, ctx, depth + 1);
            if out_name == "Value" {
                Some(ctx.prog.push(GeoInstr::VecMathValue { op, a, b, c, scale }))
            } else {
                Some(
                    ctx.prog
                        .push(GeoInstr::VecMathVector { op, a, b, c, scale }),
                )
            }
        }
        "ShaderNodeCombineXYZ" | "FunctionNodeCombineColor" => {
            let x = eval_geo_idx(node, 0, scope, ctx, depth + 1);
            let y = eval_geo_idx(node, 1, scope, ctx, depth + 1);
            let z = eval_geo_idx(node, 2, scope, ctx, depth + 1);
            let alpha = if node.bl_idname == "FunctionNodeCombineColor" {
                eval_geo_socket_f32_if_not(node, "Alpha", 1.0, scope, ctx, depth + 1)
            } else {
                None
            };
            Some(ctx.prog.push(GeoInstr::CombineXyz { x, y, z, alpha }))
        }
        "ShaderNodeSeparateXYZ" | "FunctionNodeSeparateColor" => {
            let vec = eval_geo_idx(node, 0, scope, ctx, depth + 1);
            let component = match out_name {
                "X" | "Red" => 0,
                "Y" | "Green" => 1,
                "Alpha" => 3,
                _ => 2,
            };
            Some(ctx.prog.push(GeoInstr::SeparateXyz { vec, component }))
        }
        "ShaderNodeVectorRotate" => {
            let mode = VectorRotateMode::from_blender_str(node_prop_str(
                node,
                "rotation_type",
                "AXIS_ANGLE",
            ));
            let invert = node
                .properties
                .get("invert")
                .is_some_and(SocketValue::as_bool);
            let vector = eval_geo_socket_in(node, "Vector", 0, scope, ctx, depth + 1);
            let center = eval_geo_socket_in(node, "Center", 1, scope, ctx, depth + 1);
            let axis = eval_geo_socket_in(node, "Axis", 2, scope, ctx, depth + 1);
            let angle = eval_geo_socket_in(node, "Angle", 3, scope, ctx, depth + 1);
            let rotation = eval_geo_socket_in(node, "Rotation", 4, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::VectorRotate {
                mode,
                invert,
                vector,
                center,
                axis,
                angle,
                rotation,
            }))
        }
        _ => lower_quat_rotation_node(node, scope, ctx, depth),
    }
}

fn lower_quat_rotation_node(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "FunctionNodeAxesToRotation" => {
            let primary_axis =
                AlignAxis::from_blender_str(node_prop_str(node, "primary_axis", "Z"));
            let secondary_axis =
                AlignAxis::from_blender_str(node_prop_str(node, "secondary_axis", "X"));
            let primary = eval_geo_socket_in(node, "Primary Axis", 0, scope, ctx, depth + 1);
            let secondary = eval_geo_socket_in(node, "Secondary Axis", 1, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::AxesToRotation {
                primary_axis,
                secondary_axis,
                primary,
                secondary,
            }))
        }
        "FunctionNodeAlignRotationToVector" => {
            let axis = AlignAxis::from_blender_str(node_prop_str(node, "axis", "Z"));
            let pivot = AlignPivot::from_blender_str(node_prop_str(node, "pivot_axis", "AUTO"));
            let rotation = eval_geo_socket_optional(node, "Rotation", scope, ctx, depth + 1);
            let factor = if sockets::input(node, "Factor").is_some() {
                eval_geo_socket_in(node, "Factor", 1, scope, ctx, depth + 1)
            } else {
                ctx.prog.push(GeoInstr::ConstFloat(1.0))
            };
            let vector = eval_geo_socket_in(node, "Vector", 2, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::AlignRotationToVector {
                axis,
                pivot,
                rotation,
                factor,
                vector,
            }))
        }
        "FunctionNodeRotateVector" => {
            let vector = eval_geo_socket_in(node, "Vector", 0, scope, ctx, depth + 1);
            let rotation = eval_geo_socket_in(node, "Rotation", 1, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::RotateVector { vector, rotation }))
        }
        "FunctionNodeRotateRotation" => {
            let rotation_a = eval_geo_socket_in(node, "Rotation", 0, scope, ctx, depth + 1);
            let rotation_b = eval_geo_socket_in(node, "Rotate By", 1, scope, ctx, depth + 1);
            let local_space = node_prop_str(node, "rotation_space", "GLOBAL") == "LOCAL";
            Some(ctx.prog.push(GeoInstr::RotateRotation {
                rotation_a,
                rotation_b,
                local_space,
            }))
        }
        "FunctionNodeRotationToEuler" => {
            let rotation = eval_geo_socket_in(node, "Rotation", 0, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::RotationToEuler { rotation }))
        }
        "FunctionNodeEulerToRotation" => {
            let euler = eval_geo_socket_in(node, "Euler", 0, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::EulerToRotation { euler }))
        }
        "FunctionNodeAxisAngleToRotation" => {
            let axis = eval_geo_socket_in(node, "Axis", 0, scope, ctx, depth + 1);
            let angle = eval_geo_socket_in(node, "Angle", 1, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::AxisAngleToRotation { axis, angle }))
        }
        "FunctionNodeInvertRotation" => {
            let rotation = eval_geo_socket_in(node, "Rotation", 0, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::InvertRotation { rotation }))
        }
        _ => None,
    }
}

fn lower_texture_or_switch_node(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "FunctionNodeRandomValue" => {
            let data_type = match node_prop_str(node, "data_type", "FLOAT") {
                "INT" => RandomDataType::Int,
                "BOOLEAN" => RandomDataType::Bool,
                "FLOAT_VECTOR" => RandomDataType::Vec3,
                _ => RandomDataType::Float,
            };
            let min = eval_geo_socket_in(node, "Min", 0, scope, ctx, depth + 1);
            let max = eval_geo_socket_in(node, "Max", 1, scope, ctx, depth + 1);
            let probability = eval_geo_socket_in(node, "Probability", 0, scope, ctx, depth + 1);
            let id = eval_geo_socket_optional(node, "ID", scope, ctx, depth + 1);
            let seed = eval_geo_socket_in(node, "Seed", 3, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::RandomValue {
                data_type,
                min,
                max,
                probability,
                id,
                seed,
            }))
        }
        "ShaderNodeTexNoise"
        | "ShaderNodeTexVoronoi"
        | "ShaderNodeTexWave"
        | "ShaderNodeTexWhiteNoise"
        | "ShaderNodeTexMagic"
        | "ShaderNodeTexBrick"
        | "ShaderNodeTexGabor" => textures::lower(node, out_name, scope, ctx, depth),
        "ShaderNodeTexChecker" => {
            let vector = eval_geo_socket_optional(node, "Vector", scope, ctx, depth + 1);
            let scale = eval_geo_socket_in(node, "Scale", 3, scope, ctx, depth + 1);
            let fac = ctx.prog.push(GeoInstr::CheckerTexture3d { vector, scale });
            if out_name != "Color" {
                return Some(fac);
            }
            let if_true = eval_geo_socket_in(node, "Color1", 1, scope, ctx, depth + 1);
            let if_false = eval_geo_socket_in(node, "Color2", 2, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::SwitchValue {
                ty: SwitchValueType::Vec3,
                cond: fac,
                if_false,
                if_true,
            }))
        }
        _ => lower_gradient_or_switch_node(node, scope, ctx, depth),
    }
}

fn lower_gradient_or_switch_node(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "ShaderNodeTexGradient" => {
            let vector = eval_geo_socket_optional(node, "Vector", scope, ctx, depth + 1);
            let kind = match node_prop_str(node, "gradient_type", "LINEAR") {
                "QUADRATIC" => GradientKind::Quadratic,
                "EASING" => GradientKind::Easing,
                "DIAGONAL" => GradientKind::Diagonal,
                "RADIAL" => GradientKind::Radial,
                "SPHERICAL" => GradientKind::Spherical,
                "QUADRATIC_SPHERE" => GradientKind::QuadraticSphere,
                _ => GradientKind::Linear,
            };
            Some(ctx.prog.push(GeoInstr::GradientTexture3d { vector, kind }))
        }
        "NodeEnableOutput" => enable_output::lower(node, scope, ctx, depth),
        "GeometryNodeSwitch" => {
            let input_type = node_prop_str(node, "input_type", "FLOAT");
            let cond = eval_geo_socket_in(node, "Switch", 0, scope, ctx, depth + 1);
            let if_false = eval_geo_socket_in(node, "False", 1, scope, ctx, depth + 1);
            let if_true = eval_geo_socket_in(node, "True", 2, scope, ctx, depth + 1);
            if input_type == "GEOMETRY" {
                Some(ctx.prog.push(GeoInstr::SwitchGeometry {
                    cond,
                    if_false,
                    if_true,
                }))
            } else {
                let ty = parse_switch_value_type(input_type);
                Some(ctx.prog.push(GeoInstr::SwitchValue {
                    ty,
                    cond,
                    if_false,
                    if_true,
                }))
            }
        }
        "GeometryNodeIndexSwitch" => {
            let dt = node_prop_str(node, "data_type", "GEOMETRY");
            let index = eval_geo_idx(node, 0, scope, ctx, depth + 1);
            let mut branches = Vec::new();
            for socket in node
                .inputs
                .iter()
                .skip(1)
                .filter(|s| s.identifier != "__extend__")
            {
                branches.push(eval_geo_socket(node, socket, scope, ctx, depth + 1));
            }
            if dt == "GEOMETRY" {
                Some(
                    ctx.prog
                        .push(GeoInstr::IndexSwitchGeometry { index, branches }),
                )
            } else {
                let ty = parse_switch_value_type(dt);
                Some(ctx.prog.push(GeoInstr::IndexSwitchValue {
                    ty,
                    index,
                    branches,
                }))
            }
        }
        _ => None,
    }
}
