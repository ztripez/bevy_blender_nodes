//! Lowers Blender `GeometryNodeTree` graphs (including nested `GeometryNodeGroup` calls,
//! multi-output topology/attribute nodes, `RepeatZone` loops, and modifier F-Curve drivers)
//! into a flat, topologically ordered SSA instruction list ([`GeoSsaProgram`]).

mod options;

use bevy_blender_nodes_core::{
    AlignAxis, AlignPivot, BlenderMathOp, BlenderVecMathOp, BooleanMathOp, CircleFillType,
    CompareOp, DeleteMode, IntegerMathOp, VectorRotateMode,
};
use bevy_blender_nodes_ir::{
    AttrDomainIr, ColorRampIr, CompilerDiagnostic, CurveMapIr, DiagnosticSeverity, DriverExprIr,
    GeoTreeIr, GraphNodeIr, ProjectIr, SocketValue, ValueType,
};
use openpbr_core::expr::{GradientKind, MapRangeInterp, WaveKind, WaveProfile};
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
    /// 3D vector or RGB color `Vec3`.
    Vec3,
    /// Quaternion rotation `Quat`.
    Quat,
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

/// Selected output socket of `GeometryNodeDomainSize`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DomainSizeComponent {
    /// Vertex / point count.
    PointCount,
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

/// One typed SSA instruction in a lowered [`GeoSsaProgram`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GeoInstr {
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
    /// External curve or mesh object loaded via `GeometryNodeObjectInfo`.
    ObjectInfoGeometry {
        /// Blender object name.
        object_name: String,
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
    /// Current element `Normal` field.
    FieldNormal,
    /// Current element `Index` / `ID` field.
    FieldIndex,
    /// Current point/curve `Radius` field.
    FieldRadius,
    /// Spline parameter (`Factor`, `Length`, `Index`).
    SplineParameter {
        /// Selected spline parameter component.
        kind: SplineParamKind,
    },
    /// Named attribute read (`GeometryNodeInputNamedAttribute` or synthetic projection).
    FieldNamedAttribute {
        /// Attribute name.
        name: String,
        /// Optional explicit domain override.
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
    /// `ShaderNodeMix` (`VECTOR` / `RGBA` linear mix).
    MixVec3 {
        /// Blend factor.
        factor: GeoReg,
        /// Vector at `0.0`.
        a: GeoReg,
        /// Vector at `1.0`.
        b: GeoReg,
        /// Clamp factor to `[0, 1]`.
        clamp_factor: bool,
    },
    /// `ShaderNodeValToRGB` color ramp evaluation.
    ColorRamp {
        /// Scalar factor in `[0, 1]`.
        factor: GeoReg,
        /// Extracted color ramp stops and interpolation mode.
        ramp: ColorRampIr,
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
    },
    /// `ShaderNodeSeparateXYZ` / `FunctionNodeSeparateColor`.
    SeparateXyz {
        /// Source vector.
        vec: GeoReg,
        /// Component index (`0`, `1`, or `2`).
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
    /// `ShaderNodeTexNoise` 3D Perlin fBm (`Fac` or `Color`).
    NoiseTexture3d {
        /// Optional coordinate override (`None` = `Position`).
        vector: Option<GeoReg>,
        /// Frequency scale.
        scale: GeoReg,
        /// Octave detail.
        detail: GeoReg,
        /// Octave roughness.
        roughness: GeoReg,
        /// Frequency lacunarity.
        lacunarity: GeoReg,
        /// `true` for 3-channel RGB `Color` output; `false` for scalar `Fac`.
        color_output: bool,
    },
    /// `ShaderNodeTexVoronoi` 3D F1 distance.
    VoronoiTexture3d {
        /// Optional coordinate override.
        vector: Option<GeoReg>,
        /// Frequency scale.
        scale: GeoReg,
        /// Jitter randomness in `[0, 1]`.
        randomness: GeoReg,
    },
    /// `ShaderNodeTexWave` 3D wave bands/rings.
    WaveTexture3d {
        /// Optional coordinate override.
        vector: Option<GeoReg>,
        /// Wave scale.
        scale: GeoReg,
        /// Perlin distortion amount.
        distortion: GeoReg,
        /// Distortion detail.
        detail: GeoReg,
        /// Bands vs rings spatial pattern.
        kind: WaveKind,
        /// Wave profile (`SIN`, `SAW`, `TRI`).
        profile: WaveProfile,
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
    /// `ShaderNodeTexWhiteNoise` 3D hash noise (`Value`).
    WhiteNoise3d {
        /// Optional coordinate override.
        vector: Option<GeoReg>,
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
    /// `GeometryNodeSampleCurve` (`Position`, `Tangent`, or `Normal`, `Factor` or `Length`).
    SampleCurve {
        /// Target curve geometry.
        curves: GeoReg,
        /// Normalized factor or arc-length parameter.
        param: GeoReg,
        /// `true` for `LENGTH` mode; `false` for `FACTOR` mode.
        use_length: bool,
        /// Spline index inside the curve object.
        curve_index: GeoReg,
        /// Selected output socket.
        output: SampleCurveOutput,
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
    },
    /// `GeometryNodeSampleNearest` returning nearest element index on `target_geo`.
    SampleNearest {
        /// Target geometry.
        target_geo: GeoReg,
        /// Query position (`None` = current `Position`).
        sample_position: Option<GeoReg>,
    },
    /// `GeometryNodeDomainSize` scalar count.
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
    /// `GeometryNodeRemoveNamedAttribute`.
    RemoveNamedAttribute {
        /// Input geometry.
        geo: GeoReg,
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
    /// `GeometryNodeJoinGeometry`.
    JoinGeometry {
        /// Ordered input geometry registers.
        inputs: Vec<GeoReg>,
    },
    /// `GeometryNodeBoundingBox` `Bounding Box` mesh output.
    BoundingBoxMesh {
        /// Input geometry.
        geo: GeoReg,
    },
    /// `GeometryNodeBoundingBox` `Min` or `Max` vector output.
    BoundingBoxBound {
        /// Input geometry.
        geo: GeoReg,
        /// `true` for `Max`; `false` for `Min`.
        is_max: bool,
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
        /// Point radius.
        radius: GeoReg,
    },
    /// `GeometryNodeDistributePointsOnFaces` (`RANDOM` or `POISSON`).
    DistributePointsOnFaces {
        /// Surface mesh.
        mesh: GeoReg,
        /// Optional face selection mask.
        selection: Option<GeoReg>,
        /// Points per square meter.
        density: GeoReg,
        /// Minimum Poisson disk spacing in meters.
        distance_min: GeoReg,
        /// Integer seed.
        seed: GeoReg,
        /// `true` for `POISSON` disk mode.
        poisson_disk: bool,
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
        /// Local vs global scale.
        local_space: bool,
    },
    /// `GeometryNodeRealizeInstances`.
    RealizeInstances {
        /// Input geometry.
        geo: GeoReg,
    },
    /// `GeometryNodeCurvePrimitiveLine`.
    CurveLine {
        /// Start point.
        start: GeoReg,
        /// End point.
        end: GeoReg,
    },
    /// `GeometryNodeCurvePrimitiveCircle`.
    CurveCircle {
        /// Segment resolution.
        resolution: GeoReg,
        /// Circle radius.
        radius: GeoReg,
    },
    /// `GeometryNodeCurvePrimitiveQuadrilateral`.
    CurveQuadrilateral {
        /// Rectangle width along X.
        width: GeoReg,
        /// Rectangle height along Y.
        height: GeoReg,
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
        /// Resampling mode (`Count`, `Length`, `Evaluated`).
        mode: CurveResampleMode,
        /// Sample count (for `Count`).
        count: GeoReg,
        /// Arc-length step (for `Length`).
        length: GeoReg,
    },
    /// `GeometryNodeTrimCurve` (`FACTOR` mode).
    TrimCurve {
        /// Input curves.
        curves: GeoReg,
        /// Start factor in `[0, 1]`.
        start: GeoReg,
        /// End factor in `[0, 1]`.
        end: GeoReg,
    },
    /// `GeometryNodeReverseCurve`.
    ReverseCurve {
        /// Input curves.
        curves: GeoReg,
    },
    /// `GeometryNodeSetCurveRadius`.
    SetCurveRadius {
        /// Input curves.
        curves: GeoReg,
        /// Radius scalar.
        radius: GeoReg,
    },
    /// `GeometryNodeSetCurveTilt`.
    SetCurveTilt {
        /// Input curves.
        curves: GeoReg,
        /// Tilt angle in radians.
        tilt: GeoReg,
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
    /// `GeometryNodeScaleElements` (`FACE` domain).
    ScaleElementsFaces {
        /// Input mesh.
        mesh: GeoReg,
        /// Optional face selection mask.
        selection: Option<GeoReg>,
        /// Per-face scale factor.
        scale: GeoReg,
    },
    /// `GeometryNodeSubdivideMesh`.
    SubdivideMesh {
        /// Input mesh.
        mesh: GeoReg,
        /// Subdivision levels (`0..=4`).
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
    /// `GeometryNodeMergeByDistance`.
    MergeByDistance {
        /// Input mesh.
        mesh: GeoReg,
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
}

/// Complete lowered Geometry Nodes SSA program for a [`ProjectIr`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeoSsaProgram {
    /// Linear SSA instruction stream (`GeoReg(i)` indexes `instructions[i]`).
    pub instructions: Vec<GeoInstr>,
    /// Final output geometry register feeding `NodeGroupOutput.Geometry`.
    pub final_output: GeoReg,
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
                Some(GeoInstr::InputParam { name, .. } | GeoInstr::VectorParam { name, .. }) => {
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
        matches!(
            self,
            Self::InputGeometry
                | Self::ObjectInfoGeometry { .. }
                | Self::CollectionInfo { .. }
                | Self::SwitchGeometry { .. }
                | Self::IndexSwitchGeometry { .. }
                | Self::StoreNamedAttribute { .. }
                | Self::RemoveNamedAttribute { .. }
                | Self::SetPosition { .. }
                | Self::TransformGeometry { .. }
                | Self::DeleteGeometry { .. }
                | Self::SeparateGeometry { .. }
                | Self::JoinGeometry { .. }
                | Self::BoundingBoxMesh { .. }
                | Self::PointsPrimitive { .. }
                | Self::MeshToPoints { .. }
                | Self::DistributePointsOnFaces { .. }
                | Self::InstanceOnPoints { .. }
                | Self::TranslateInstances { .. }
                | Self::RotateInstances { .. }
                | Self::ScaleInstances { .. }
                | Self::RealizeInstances { .. }
                | Self::CurveLine { .. }
                | Self::CurveCircle { .. }
                | Self::CurveQuadrilateral { .. }
                | Self::CurveSpiral { .. }
                | Self::CurveQuadraticBezier { .. }
                | Self::CurveBezierSegment { .. }
                | Self::ResampleCurve { .. }
                | Self::TrimCurve { .. }
                | Self::ReverseCurve { .. }
                | Self::SetCurveRadius { .. }
                | Self::SetCurveTilt { .. }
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
                | Self::ScaleElementsFaces { .. }
                | Self::SubdivideMesh { .. }
                | Self::TriangulateMesh { .. }
                | Self::FlipFaces { .. }
                | Self::MergeByDistance { .. }
                | Self::SetShadeSmooth { .. }
                | Self::SetMaterialIndex { .. }
                | Self::RepeatLoopGeo { .. }
                | Self::RepeatZone { .. }
        )
    }

    /// Returns `true` when this instruction builds topology, stochastic samples, spline frames, or
    /// structural attributes, anchoring any upstream `InputParam`s into `ExecStage::CpuCreation`.
    pub const fn is_creation_anchor(&self) -> bool {
        matches!(
            self,
            Self::RandomValue { .. }
                | Self::SampleCurve { .. }
                | Self::CurveLength { .. }
                | Self::StoreNamedAttribute { .. }
                | Self::RemoveNamedAttribute { .. }
                | Self::PointsPrimitive { .. }
                | Self::MeshToPoints { .. }
                | Self::DistributePointsOnFaces { .. }
                | Self::RealizeInstances { .. }
                | Self::CurveLine { .. }
                | Self::CurveCircle { .. }
                | Self::CurveQuadrilateral { .. }
                | Self::CurveSpiral { .. }
                | Self::CurveQuadraticBezier { .. }
                | Self::CurveBezierSegment { .. }
                | Self::ResampleCurve { .. }
                | Self::TrimCurve { .. }
                | Self::ReverseCurve { .. }
                | Self::SetCurveRadius { .. }
                | Self::SetCurveTilt { .. }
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
                | Self::ScaleElementsFaces { .. }
                | Self::SubdivideMesh { .. }
                | Self::TriangulateMesh { .. }
                | Self::FlipFaces { .. }
                | Self::MergeByDistance { .. }
                | Self::RepeatZone { .. }
        )
    }

    /// Direct SSA operand registers read by this instruction.
    pub fn operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::InputGeometry
            | Self::InputParam { .. }
            | Self::VectorParam { .. }
            | Self::DrivenParam { .. }
            | Self::ConstFloat(_)
            | Self::ConstInt(_)
            | Self::ConstBool(_)
            | Self::ConstVec3(_)
            | Self::ObjectInfoGeometry { .. }
            | Self::CollectionInfo { .. }
            | Self::FieldPosition
            | Self::FieldNormal
            | Self::FieldIndex
            | Self::FieldRadius
            | Self::SplineParameter { .. }
            | Self::FieldNamedAttribute { .. }
            | Self::RepeatLoopGeo { .. }
            | Self::RepeatLoopIteration { .. } => Vec::new(),
            Self::Math { a, b, c, .. } | Self::IntegerMath { a, b, c, .. } => vec![*a, *b, *c],
            Self::BooleanMath { a, b, .. } => vec![*a, *b],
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
            Self::MixFloat { factor, a, b, .. } | Self::MixVec3 { factor, a, b, .. } => {
                vec![*factor, *a, *b]
            }
            Self::ColorRamp { factor, .. } => vec![*factor],
            Self::FloatCurve { factor, value, .. } => vec![*factor, *value],
            Self::VecMathVector { a, b, c, scale, .. }
            | Self::VecMathValue { a, b, c, scale, .. } => vec![*a, *b, *c, *scale],
            Self::CombineXyz { x, y, z } => vec![*x, *y, *z],
            Self::SeparateXyz { vec, .. } => vec![*vec],
            Self::VectorRotate {
                vector,
                center,
                axis,
                angle,
                rotation,
                ..
            } => vec![*vector, *center, *axis, *angle, *rotation],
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
            Self::NoiseTexture3d {
                vector,
                scale,
                detail,
                roughness,
                lacunarity,
                ..
            } => {
                let mut v = vec![*scale, *detail, *roughness, *lacunarity];
                if let Some(vr) = vector {
                    v.push(*vr);
                }
                v
            }
            Self::VoronoiTexture3d {
                vector,
                scale,
                randomness,
            } => {
                let mut v = vec![*scale, *randomness];
                if let Some(vr) = vector {
                    v.push(*vr);
                }
                v
            }
            Self::WaveTexture3d {
                vector,
                scale,
                distortion,
                detail,
                ..
            } => {
                let mut v = vec![*scale, *distortion, *detail];
                if let Some(vr) = vector {
                    v.push(*vr);
                }
                v
            }
            Self::CheckerTexture3d { vector, scale } => {
                let mut v = vec![*scale];
                if let Some(vr) = vector {
                    v.push(*vr);
                }
                v
            }
            Self::GradientTexture3d { vector, .. } | Self::WhiteNoise3d { vector } => {
                vector.iter().copied().collect()
            }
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
            _ => self.query_and_attr_operand_regs(),
        }
    }

    fn query_and_attr_operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::CurveLength { curves } | Self::ReverseCurve { curves } => vec![*curves],
            Self::SampleIndex {
                target_geo,
                value_field,
                index_field,
                ..
            } => vec![*target_geo, *value_field, *index_field],
            Self::SampleNearest {
                target_geo,
                sample_position,
            } => {
                let mut v = vec![*target_geo];
                if let Some(sp) = sample_position {
                    v.push(*sp);
                }
                v
            }
            Self::DomainSize { geo, .. }
            | Self::RemoveNamedAttribute { geo, .. }
            | Self::BoundingBoxMesh { geo }
            | Self::BoundingBoxBound { geo, .. }
            | Self::RealizeInstances { geo } => vec![*geo],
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
            _ => self.mesh_and_curve_operand_regs(),
        }
    }

    fn mesh_and_curve_operand_regs(&self) -> Vec<GeoReg> {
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
            Self::DeleteGeometry { geo, selection, .. }
            | Self::SeparateGeometry { geo, selection, .. } => vec![*geo, *selection],
            Self::JoinGeometry { inputs } => inputs.clone(),
            Self::PointsPrimitive {
                count,
                position,
                radius,
            } => vec![*count, *position, *radius],
            Self::MeshToPoints { mesh, radius, .. } => vec![*mesh, *radius],
            Self::DistributePointsOnFaces {
                mesh,
                selection,
                density,
                distance_min,
                seed,
                ..
            } => {
                let mut v = vec![*mesh, *density, *distance_min, *seed];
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
            }
            | Self::RotateInstances {
                instances,
                selection,
                rotation: vec_reg,
                ..
            }
            | Self::ScaleInstances {
                instances,
                selection,
                scale: vec_reg,
                ..
            } => {
                let mut v = vec![*instances, *vec_reg];
                if let Some(s) = selection {
                    v.push(*s);
                }
                v
            }
            _ => self.curve_operand_regs(),
        }
    }

    fn curve_operand_regs(&self) -> Vec<GeoReg> {
        match self {
            Self::CurveLine { start, end } => vec![*start, *end],
            Self::CurveCircle { resolution, radius } => vec![*resolution, *radius],
            Self::CurveQuadrilateral { width, height } => vec![*width, *height],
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
            Self::ResampleCurve {
                curves,
                count,
                length,
                ..
            }
            | Self::CurveToPoints {
                curves,
                count,
                length,
                ..
            } => vec![*curves, *count, *length],
            Self::TrimCurve { curves, start, end } => vec![*curves, *start, *end],
            Self::SetCurveRadius {
                curves,
                radius: val,
            }
            | Self::SetCurveTilt { curves, tilt: val } => vec![*curves, *val],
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
            Self::ScaleElementsFaces {
                mesh,
                selection,
                scale: val,
            }
            | Self::SetShadeSmooth {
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
            Self::MergeByDistance { mesh, distance } => vec![*mesh, *distance],
            Self::RepeatZone {
                iterations,
                init_geo,
                body_out_geo,
                ..
            } => vec![*iterations, *init_geo, *body_out_geo],
            _ => Vec::new(),
        }
    }
}

/// Lowers the root `GeometryNodeTree` (and all nested `GeometryNodeGroup` subtrees) of `project`
/// into a [`GeoSsaProgram`] plus any [`CompilerDiagnostic`]s.
pub fn lower_geometry_project(project: &ProjectIr) -> (GeoSsaProgram, Vec<CompilerDiagnostic>) {
    let mut diagnostics = Vec::new();
    let mut prog = GeoSsaProgram {
        instructions: Vec::new(),
        final_output: GeoReg(0),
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
    root_bindings.insert("Geometry".to_string(), in_geo);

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
        if inp.is_custom_property() {
            continue;
        }
        let reg = if let Some(drv) = project
            .modifier_drivers
            .iter()
            .find(|d| d.socket_name == inp.name)
        {
            prog.push(GeoInstr::DrivenParam {
                variables: drv.variables.clone(),
                expr: drv.expr.clone(),
            })
        } else if inp.value_type == ValueType::Vec3 {
            prog.push(GeoInstr::VectorParam {
                name: inp.name.clone(),
                rust_ident: inp.rust_ident.clone(),
                default_value: inp.default_value.as_vec3(),
            })
        } else {
            prog.push(GeoInstr::InputParam {
                name: inp.name.clone(),
                rust_ident: inp.rust_ident.clone(),
                default_value: inp.default_value.as_f32(),
                is_int: inp.value_type == ValueType::Int,
                is_bool: inp.value_type == ValueType::Bool,
            })
        };
        if let bevy_blender_nodes_ir::InputSourceIr::ModifierSocket { identifier } = &inp.source {
            root_bindings.insert(identifier.clone(), reg);
        }
        root_bindings.insert(inp.name.clone(), reg);
    }

    for drv in &project.modifier_drivers {
        if !root_bindings.contains_key(&drv.socket_name) {
            let reg = prog.push(GeoInstr::DrivenParam {
                variables: drv.variables.clone(),
                expr: drv.expr.clone(),
            });
            root_bindings.insert(drv.socket_name.clone(), reg);
            root_bindings.insert(drv.socket_identifier.clone(), reg);
        }
    }

    let mut lctx = GeoLowerCtx {
        project,
        prog: &mut prog,
        diagnostics: &mut diagnostics,
        next_repeat_slot: 0,
        active_groups: BTreeSet::new(),
    };

    let final_reg = lower_tree_output(root_tree, &root_bindings, None, &mut lctx, 0);
    prog.final_output = final_reg;
    (prog, diagnostics)
}

struct GeoLowerCtx<'a> {
    project: &'a ProjectIr,
    prog: &'a mut GeoSsaProgram,
    diagnostics: &'a mut Vec<CompilerDiagnostic>,
    next_repeat_slot: u32,
    active_groups: BTreeSet<String>,
}

struct TreeScope<'a> {
    tree: &'a GeoTreeIr,
    inputs: BTreeMap<String, GeoReg>,
    memo: BTreeMap<(String, String), GeoReg>,
    node_primary_geo: BTreeMap<String, GeoReg>,
    resolving: BTreeSet<(String, String)>,
}

fn lower_tree_output(
    tree: &GeoTreeIr,
    inputs: &BTreeMap<String, GeoReg>,
    requested_out_name: Option<&str>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    if ctx.active_groups.contains(&tree.name) {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: tree.name.clone(),
            node: "<cycle>".to_string(),
            bl_idname: "GeometryNodeGroup".to_string(),
            message: "recursive geometry group reference".to_string(),
        });
        return ctx.prog.push(GeoInstr::InputGeometry);
    }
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
        return ctx.prog.push(GeoInstr::InputGeometry);
    };
    let mut scope = TreeScope {
        tree,
        inputs: inputs.clone(),
        memo: BTreeMap::new(),
        node_primary_geo: BTreeMap::new(),
        resolving: BTreeSet::new(),
    };
    let target = match requested_out_name {
        Some(id) => sink
            .inputs
            .iter()
            .find(|s| s.identifier == id || s.name == id),
        None => sink
            .inputs
            .iter()
            .find(|s| s.bl_idname == "NodeSocketGeometry"),
    };
    ctx.active_groups.insert(tree.name.clone());
    let reg = if let Some(target) = target {
        eval_geo_socket_ident(sink, &target.identifier, 0, &mut scope, ctx, depth)
    } else {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: tree.name.clone(),
            node: sink.name.clone(),
            bl_idname: sink.bl_idname.clone(),
            message: "missing requested group output socket".into(),
        });
        ctx.prog.push(GeoInstr::InputGeometry)
    };
    ctx.active_groups.remove(&tree.name);
    reg
}

fn find_geo_node<'a>(tree: &'a GeoTreeIr, name: &str) -> Option<&'a GraphNodeIr> {
    tree.nodes.iter().find(|n| n.name == name)
}

fn has_incoming_link(tree: &GeoTreeIr, node_name: &str, sock_ident: &str) -> bool {
    tree.links
        .iter()
        .any(|l| l.to_node == node_name && l.to_socket == sock_ident)
}

fn eval_geo_socket_in(
    node: &GraphNodeIr,
    sock_name: &str,
    fallback_idx: usize,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    if let Some(sock) = node
        .inputs
        .iter()
        .find(|s| s.name == sock_name)
        .or_else(|| node.inputs.get(fallback_idx))
    {
        eval_geo_socket_ident(node, &sock.identifier, fallback_idx, scope, ctx, depth)
    } else {
        ctx.prog.push(GeoInstr::ConstFloat(0.0))
    }
}

fn eval_geo_socket_optional(
    node: &GraphNodeIr,
    sock_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let sock = node.inputs.iter().find(|s| s.name == sock_name)?;
    if has_incoming_link(scope.tree, &node.name, &sock.identifier) {
        Some(eval_geo_socket_ident(
            node,
            &sock.identifier,
            0,
            scope,
            ctx,
            depth,
        ))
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
    let sock = node.inputs.iter().find(|s| s.name == sock_name)?;
    if has_incoming_link(scope.tree, &node.name, &sock.identifier) {
        Some(eval_geo_socket_ident(
            node,
            &sock.identifier,
            0,
            scope,
            ctx,
            depth,
        ))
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

fn eval_geo_socket_int_if_nonzero(
    node: &GraphNodeIr,
    sock_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let sock = node.inputs.iter().find(|s| s.name == sock_name)?;
    if has_incoming_link(scope.tree, &node.name, &sock.identifier) {
        Some(eval_geo_socket_ident(
            node,
            &sock.identifier,
            0,
            scope,
            ctx,
            depth,
        ))
    } else if let Some(def) = &sock.default_value
        && def.as_i32() != 0
    {
        Some(ctx.prog.push(GeoInstr::ConstInt(def.as_i32())))
    } else {
        None
    }
}

fn eval_geo_socket_ident(
    node: &GraphNodeIr,
    sock_ident: &str,
    fallback_idx: usize,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    if let Some(link) = scope
        .tree
        .links
        .iter()
        .find(|l| l.to_node == node.name && l.to_socket == sock_ident)
    {
        return eval_geo_node_out(
            &link.from_node,
            &link.from_socket,
            &link.from_socket_name,
            scope,
            ctx,
            depth + 1,
        );
    }

    if let Some(sock) = node
        .inputs
        .iter()
        .find(|s| s.identifier == sock_ident)
        .or_else(|| node.inputs.get(fallback_idx))
    {
        if let Some(def) = &sock.default_value {
            return literal_to_reg(def, &sock.bl_idname, ctx.prog);
        }
        if sock.bl_idname == "NodeSocketGeometry" {
            return ctx.prog.push(GeoInstr::JoinGeometry { inputs: Vec::new() });
        }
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
        eval_geo_socket_ident(node, &s.identifier, idx, scope, ctx, depth)
    } else {
        ctx.prog.push(GeoInstr::ConstFloat(0.0))
    }
}

fn literal_to_reg(val: &SocketValue, bl_idname: &str, prog: &mut GeoSsaProgram) -> GeoReg {
    if bl_idname.contains("Vector") || bl_idname.contains("Rotation") || bl_idname.contains("Color")
    {
        prog.push(GeoInstr::ConstVec3(val.as_vec3()))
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
            _ => prog.push(GeoInstr::ConstFloat(val.as_f32())),
        }
    }
}

fn node_prop_str<'a>(node: &'a GraphNodeIr, key: &str, default: &'a str) -> &'a str {
    node.properties
        .get(key)
        .and_then(SocketValue::as_str)
        .unwrap_or(default)
}

fn parse_domain(s: &str) -> AttrDomainIr {
    match s {
        "EDGE" => AttrDomainIr::Edge,
        "FACE" | "FACES" => AttrDomainIr::Face,
        "CORNER" => AttrDomainIr::Corner,
        "INSTANCE" | "INSTANCES" => AttrDomainIr::Instance,
        _ => AttrDomainIr::Point,
    }
}

fn parse_attr_storage_type(s: &str) -> AttrStorageType {
    match s {
        "INT" => AttrStorageType::Int,
        "BOOLEAN" => AttrStorageType::Bool,
        "FLOAT_VECTOR" | "FLOAT_COLOR" | "BYTE_COLOR" => AttrStorageType::Vec3,
        _ => AttrStorageType::Float,
    }
}

fn parse_switch_value_type(s: &str) -> SwitchValueType {
    match s {
        "INT" => SwitchValueType::Int,
        "BOOLEAN" => SwitchValueType::Bool,
        "VECTOR" | "RGBA" => SwitchValueType::Vec3,
        "ROTATION" => SwitchValueType::Quat,
        _ => SwitchValueType::Float,
    }
}

fn eval_geo_node_out(
    node_name: &str,
    out_ident: &str,
    out_name: &str,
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

    let reg = if let Err(message) = options::validate(node, scope.tree, ctx.project, out_name) {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: scope.tree.name.clone(),
            node: node.name.clone(),
            bl_idname: node.bl_idname.clone(),
            message,
        });
        ctx.prog.push(GeoInstr::ConstFloat(0.0))
    } else if let Some(r) = lower_group_or_io_node(node, out_ident, out_name, scope, ctx, depth) {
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
    } else {
        ctx.diagnostics.push(CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            tree: scope.tree.name.clone(),
            node: node.name.clone(),
            bl_idname: node.bl_idname.clone(),
            message: format!(
                "unsupported Geometry Node `{}` in 0.1.0 profile",
                node.bl_idname
            ),
        });
        ctx.prog.push(GeoInstr::ConstFloat(0.0))
    };

    scope.resolving.remove(&memo_key);
    scope.memo.insert(memo_key, reg);
    reg
}

fn lower_group_or_io_node(
    node: &GraphNodeIr,
    out_ident: &str,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "NodeGroupInput" => Some(
            scope
                .inputs
                .get(out_ident)
                .or_else(|| scope.inputs.get(out_name))
                .copied()
                .unwrap_or_else(|| ctx.prog.push(GeoInstr::ConstFloat(0.0))),
        ),
        "NodeReroute" => Some(eval_geo_socket_in(node, "Input", 0, scope, ctx, depth + 1)),
        "GeometryNodeGroup" => {
            let sub_name = node_prop_str(node, "node_tree", "");
            if let Some(sub_tree) = ctx.project.geo_trees.get(sub_name) {
                let mut sub_inputs = BTreeMap::new();
                for (idx, sock) in node.inputs.iter().enumerate() {
                    let r =
                        eval_geo_socket_ident(node, &sock.identifier, idx, scope, ctx, depth + 1);
                    sub_inputs.insert(sock.name.clone(), r);
                    sub_inputs.insert(sock.identifier.clone(), r);
                }
                let req = Some(if out_ident.is_empty() {
                    out_name
                } else {
                    out_ident
                });
                Some(lower_tree_output(
                    sub_tree,
                    &sub_inputs,
                    req,
                    ctx,
                    depth + 1,
                ))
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
        "GeometryNodeObjectInfo" => {
            let obj_name = node
                .inputs
                .iter()
                .find(|s| s.name == "Object")
                .and_then(|s| s.default_value.as_ref())
                .and_then(SocketValue::as_str)
                .or_else(|| {
                    node.properties
                        .get("object_name")
                        .and_then(SocketValue::as_str)
                })
                .unwrap_or("")
                .to_string();
            Some(ctx.prog.push(GeoInstr::ObjectInfoGeometry {
                object_name: obj_name,
            }))
        }
        "GeometryNodeCollectionInfo" => lower_collection_info(node, scope, ctx),
        "GeometryNodeRepeatOutput" => Some(lower_repeat_zone(node, scope, ctx, depth)),
        _ => None,
    }
}

fn lower_collection_info(
    node: &GraphNodeIr,
    scope: &TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) -> Option<GeoReg> {
    let literal = |name| {
        node.inputs
            .iter()
            .find(|s| s.name == name)
            .and_then(|s| s.default_value.as_ref())
    };
    if node
        .inputs
        .iter()
        .any(|s| has_incoming_link(scope.tree, &node.name, &s.identifier))
    {
        return unsupported_operation("linked Collection Info options", node, scope, ctx);
    }
    if literal("Reset Children").is_some_and(SocketValue::as_bool)
        || node_prop_str(node, "transform_space", "ORIGINAL") != "ORIGINAL"
    {
        return unsupported_operation(
            "Reset Children or relative Collection Info transforms",
            node,
            scope,
            ctx,
        );
    }
    let name = literal("Collection")
        .and_then(SocketValue::as_str)
        .or_else(|| {
            node.properties
                .get("collection_name")
                .and_then(SocketValue::as_str)
        })
        .unwrap_or_default();
    if !ctx.project.collections.contains_key(name) {
        return unsupported_operation(
            &format!("missing exported collection {name:?}"),
            node,
            scope,
            ctx,
        );
    }
    Some(ctx.prog.push(GeoInstr::CollectionInfo {
        collection_name: name.to_string(),
        separate_children: literal("Separate Children").is_some_and(SocketValue::as_bool),
    }))
}

fn lower_repeat_zone(
    repeat_out: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> GeoReg {
    let repeat_in_opt = scope.tree.nodes.iter().find(|n| {
        n.bl_idname == "GeometryNodeRepeatInput"
            && (n.paired_output_node.as_deref() == Some(repeat_out.name.as_str())
                || n.paired_output_node.is_none())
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
    let init_geo = eval_geo_socket_in(repeat_in, "Geometry", 1, scope, ctx, depth + 1);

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
    body_scope
        .memo
        .insert((repeat_in.name.clone(), "Geometry".to_string()), loop_geo);
    body_scope
        .memo
        .insert((repeat_in.name.clone(), "Iteration".to_string()), loop_iter);
    for out_sock in &repeat_in.outputs {
        if out_sock.name == "Geometry" || out_sock.bl_idname.contains("Geometry") {
            body_scope.memo.insert(
                (repeat_in.name.clone(), out_sock.identifier.clone()),
                loop_geo,
            );
        } else if out_sock.name == "Iteration" {
            body_scope.memo.insert(
                (repeat_in.name.clone(), out_sock.identifier.clone()),
                loop_iter,
            );
        }
    }

    let body_out_geo =
        eval_geo_socket_in(repeat_out, "Geometry", 0, &mut body_scope, ctx, depth + 1);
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
    match node.bl_idname.as_str() {
        "GeometryNodeInputPosition" => Some(ctx.prog.push(GeoInstr::FieldPosition)),
        "GeometryNodeInputNormal" => Some(ctx.prog.push(GeoInstr::FieldNormal)),
        "GeometryNodeInputIndex" | "GeometryNodeInputID" => {
            Some(ctx.prog.push(GeoInstr::FieldIndex))
        }
        "GeometryNodeInputRadius" => Some(ctx.prog.push(GeoInstr::FieldRadius)),
        "GeometryNodeSplineParameter" => {
            let kind = match out_name {
                "Length" => SplineParamKind::Length,
                "Index" => SplineParamKind::Index,
                _ => SplineParamKind::Factor,
            };
            Some(ctx.prog.push(GeoInstr::SplineParameter { kind }))
        }
        "GeometryNodeInputNamedAttribute" => {
            let attr_name = node
                .inputs
                .iter()
                .find(|s| s.name == "Name")
                .and_then(|s| s.default_value.as_ref())
                .and_then(SocketValue::as_str)
                .unwrap_or("")
                .to_string();
            let ty = parse_attr_storage_type(node_prop_str(node, "data_type", "FLOAT"));
            Some(ctx.prog.push(GeoInstr::FieldNamedAttribute {
                name: attr_name,
                domain: None,
                ty,
            }))
        }
        "GeometryNodeStoreNamedAttribute" => {
            let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let attr_name = node
                .inputs
                .iter()
                .find(|s| s.name == "Name")
                .and_then(|s| s.default_value.as_ref())
                .and_then(SocketValue::as_str)
                .unwrap_or("")
                .to_string();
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
        "GeometryNodeCaptureAttribute" => {
            let cap_name = format!("_cap_{}_{}", depth, node.name);
            let domain = parse_domain(node_prop_str(node, "domain", "POINT"));
            let dt_str = node.dynamic_items.first().map_or_else(
                || node_prop_str(node, "data_type", "FLOAT"),
                |d| d.data_type.as_str(),
            );
            let ty = parse_attr_storage_type(dt_str);
            let geo_reg = if let Some(&existing) = scope.node_primary_geo.get(&node.name) {
                existing
            } else {
                let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
                let val = eval_geo_idx(node, 1, scope, ctx, depth + 1);
                let r = ctx.prog.push(GeoInstr::StoreNamedAttribute {
                    geo,
                    domain,
                    selection: None,
                    name: cap_name.clone(),
                    value: val,
                    ty,
                });
                scope.node_primary_geo.insert(node.name.clone(), r);
                r
            };
            if out_name == "Geometry" || out_name.is_empty() {
                Some(geo_reg)
            } else {
                Some(ctx.prog.push(GeoInstr::FieldNamedAttribute {
                    name: cap_name,
                    domain: Some(domain),
                    ty,
                }))
            }
        }
        "GeometryNodeRemoveNamedAttribute" => {
            let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let name = node
                .inputs
                .iter()
                .find(|s| s.name == "Name")
                .and_then(|s| s.default_value.as_ref())
                .and_then(SocketValue::as_str)
                .unwrap_or("")
                .to_string();
            Some(ctx.prog.push(GeoInstr::RemoveNamedAttribute { geo, name }))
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
            Some(ctx.prog.push(GeoInstr::SampleIndex {
                target_geo,
                domain,
                value_field,
                index_field,
            }))
        }
        "GeometryNodeSampleNearest" => {
            let target_geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let sample_position =
                eval_geo_socket_optional(node, "Sample Position", scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::SampleNearest {
                target_geo,
                sample_position,
            }))
        }
        "GeometryNodeDomainSize" => {
            let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let component = match out_name {
                "Edge Count" => DomainSizeComponent::EdgeCount,
                "Face Count" => DomainSizeComponent::FaceCount,
                "Face Corner Count" => DomainSizeComponent::CornerCount,
                "Spline Count" => DomainSizeComponent::SplineCount,
                "Instance Count" => DomainSizeComponent::InstanceCount,
                _ => DomainSizeComponent::PointCount,
            };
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
            Some(ctx.prog.push(GeoInstr::AttributeStatistic {
                geo,
                domain,
                selection,
                attribute,
                stat,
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
            let offset = if end_points {
                eval_geo_socket_in(node, "End Location", 3, scope, ctx, depth + 1)
            } else {
                eval_geo_socket_in(node, "Offset", 3, scope, ctx, depth + 1)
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
        "GeometryNodeExtrudeMesh" => Some(lower_extrude(node, out_name, scope, ctx, depth)),
        "GeometryNodeScaleElements" => {
            let mesh = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let scale = eval_geo_socket_in(node, "Scale", 2, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::ScaleElementsFaces {
                mesh,
                selection,
                scale,
            }))
        }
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
        "GeometryNodeMergeByDistance" => {
            let mesh = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            let distance = eval_geo_socket_in(node, "Distance", 2, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::MergeByDistance { mesh, distance }))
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
    let quad = node.inputs.iter().find(|s| s.name == "Quad Method");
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
            GeoInstr::InputGeometry if ctx.project.input_mesh.as_ref().is_none_or(small_mesh) => {}
            GeoInstr::ObjectInfoGeometry { object_name }
                if ctx
                    .project
                    .referenced_meshes
                    .get(object_name)
                    .is_some_and(small_mesh) => {}
            GeoInstr::SetPosition { geo, .. }
            | GeoInstr::TransformGeometry { geo, .. }
            | GeoInstr::RemoveNamedAttribute { geo, .. }
            | GeoInstr::StoreNamedAttribute { geo, .. }
            | GeoInstr::SetMaterialIndex { mesh: geo, .. }
            | GeoInstr::ScaleElementsFaces { mesh: geo, .. }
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
            let mat_name = node
                .inputs
                .iter()
                .find(|s| s.name == "Material")
                .and_then(|s| s.default_value.as_ref())
                .and_then(SocketValue::as_str)
                .unwrap_or("");
            let idx = ctx
                .project
                .materials
                .iter()
                .position(|m| m.name == mat_name)
                .unwrap_or(0) as i32;
            let material_index = ctx.prog.push(GeoInstr::ConstInt(idx));
            Some(ctx.prog.push(GeoInstr::SetMaterialIndex {
                mesh,
                selection,
                material_index,
            }))
        }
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
        "GeometryNodeJoinGeometry" => {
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
                    &link.from_socket_name,
                    scope,
                    ctx,
                    depth + 1,
                ));
            }
            Some(ctx.prog.push(GeoInstr::JoinGeometry { inputs }))
        }
        "GeometryNodeBoundingBox" => {
            let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
            match out_name {
                "Min" => Some(
                    ctx.prog
                        .push(GeoInstr::BoundingBoxBound { geo, is_max: false }),
                ),
                "Max" => Some(
                    ctx.prog
                        .push(GeoInstr::BoundingBoxBound { geo, is_max: true }),
                ),
                _ => Some(ctx.prog.push(GeoInstr::BoundingBoxMesh { geo })),
            }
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
            let reverse = node
                .inputs
                .iter()
                .find(|s| s.name == "Reverse")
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
            let mode = match node_prop_str(node, "mode", "COUNT") {
                "LENGTH" => CurveResampleMode::Length,
                "EVALUATED" => CurveResampleMode::Evaluated,
                _ => CurveResampleMode::Count,
            };
            let count = eval_geo_socket_in(node, "Count", 2, scope, ctx, depth + 1);
            let length = eval_geo_socket_in(node, "Length", 3, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::ResampleCurve {
                curves,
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
                _ => SampleCurveOutput::Position,
            };
            Some(ctx.prog.push(GeoInstr::SampleCurve {
                curves,
                param,
                use_length,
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
        "GeometryNodeTrimCurve" => {
            let curves = eval_geo_socket_in(node, "Curve", 0, scope, ctx, depth + 1);
            let start = eval_geo_socket_in(node, "Start", 2, scope, ctx, depth + 1);
            let end = eval_geo_socket_in(node, "End", 3, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::TrimCurve { curves, start, end }))
        }
        "GeometryNodeReverseCurve" => {
            let curves = eval_geo_socket_in(node, "Curve", 0, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::ReverseCurve { curves }))
        }
        "GeometryNodeSetCurveRadius" => {
            let curves = eval_geo_socket_in(node, "Curve", 0, scope, ctx, depth + 1);
            let radius = eval_geo_socket_in(node, "Radius", 2, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::SetCurveRadius { curves, radius }))
        }
        "GeometryNodeSetCurveTilt" => {
            let curves = eval_geo_socket_in(node, "Curve", 0, scope, ctx, depth + 1);
            let tilt = eval_geo_socket_in(node, "Tilt", 2, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::SetCurveTilt { curves, tilt }))
        }
        "GeometryNodeCurveToMesh" => {
            let curves = eval_geo_socket_in(node, "Curve", 0, scope, ctx, depth + 1);
            let profile_curve =
                eval_geo_socket_optional(node, "Profile Curve", scope, ctx, depth + 1);
            let scale = if node.inputs.iter().any(|s| s.name == "Scale") {
                eval_geo_socket_in(node, "Scale", 2, scope, ctx, depth + 1)
            } else {
                ctx.prog.push(GeoInstr::ConstFloat(1.0))
            };
            let fill_caps = node
                .inputs
                .iter()
                .find(|s| s.name == "Fill Caps")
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
            let radius = eval_geo_socket_in(node, "Radius", 3, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::MeshToPoints {
                mesh,
                domain,
                radius,
            }))
        }
        "GeometryNodeDistributePointsOnFaces" => match out_name {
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
                let mesh = eval_geo_socket_in(node, "Mesh", 0, scope, ctx, depth + 1);
                let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
                let poisson_disk = node_prop_str(node, "distribute_method", "RANDOM") == "POISSON";
                let density = if poisson_disk && node.inputs.iter().any(|s| s.name == "Density Max")
                {
                    eval_geo_socket_in(node, "Density Max", 3, scope, ctx, depth + 1)
                } else {
                    eval_geo_socket_in(node, "Density", 4, scope, ctx, depth + 1)
                };
                let distance_min =
                    eval_geo_socket_in(node, "Distance Min", 2, scope, ctx, depth + 1);
                let seed = eval_geo_socket_in(node, "Seed", 6, scope, ctx, depth + 1);
                Some(ctx.prog.push(GeoInstr::DistributePointsOnFaces {
                    mesh,
                    selection,
                    density,
                    distance_min,
                    seed,
                    poisson_disk,
                }))
            }
        },
        _ => lower_instance_transform_node(node, scope, ctx, depth),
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
            let pick_instance = node
                .inputs
                .iter()
                .find(|s| s.name == "Pick Instance")
                .and_then(|s| s.default_value.as_ref())
                .is_some_and(SocketValue::as_bool);
            let instance_index =
                eval_geo_socket_int_if_nonzero(node, "Instance Index", scope, ctx, depth + 1);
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
            let local_space = node
                .inputs
                .iter()
                .find(|s| s.name == "Local Space")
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
            let local_space = node
                .inputs
                .iter()
                .find(|s| s.name == "Local Space")
                .and_then(|s| s.default_value.as_ref())
                .is_none_or(SocketValue::as_bool);
            Some(ctx.prog.push(GeoInstr::RotateInstances {
                instances,
                selection,
                rotation,
                local_space,
            }))
        }
        "GeometryNodeScaleInstances" => {
            let instances = eval_geo_socket_in(node, "Instances", 0, scope, ctx, depth + 1);
            let selection = eval_geo_socket_optional(node, "Selection", scope, ctx, depth + 1);
            let scale = eval_geo_socket_in(node, "Scale", 2, scope, ctx, depth + 1);
            let local_space = node
                .inputs
                .iter()
                .find(|s| s.name == "Local Space")
                .and_then(|s| s.default_value.as_ref())
                .is_none_or(SocketValue::as_bool);
            Some(ctx.prog.push(GeoInstr::ScaleInstances {
                instances,
                selection,
                scale,
                local_space,
            }))
        }
        "GeometryNodeRealizeInstances" => lower_realize_instances(node, scope, ctx, depth),
        _ => None,
    }
}

fn lower_realize_instances(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    let geo = eval_geo_socket_in(node, "Geometry", 0, scope, ctx, depth + 1);
    if ctx.prog.reachable_from(geo).iter().any(|r| {
        matches!(
            ctx.prog.instructions[r.0 as usize],
            GeoInstr::CollectionInfo { .. }
        )
    }) {
        return unsupported_operation("Realize Instances on a packed collection", node, scope, ctx);
    }
    for option in ["Selection", "Realize All"] {
        if let Some(socket) = node.inputs.iter().find(|s| s.name == option)
            && (has_incoming_link(scope.tree, &node.name, &socket.identifier)
                || socket.default_value.as_ref().is_some_and(|v| !v.as_bool()))
        {
            return unsupported_operation(
                "selective or depth-limited Realize Instances",
                node,
                scope,
                ctx,
            );
        }
    }
    Some(ctx.prog.push(GeoInstr::RealizeInstances { geo }))
}

fn lower_math_or_rotation_node(
    node: &GraphNodeIr,
    out_name: &str,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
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
        "FunctionNodeIntegerMath" => {
            let op_str = node_prop_str(node, "operation", "ADD");
            let op = IntegerMathOp::from_blender_str(op_str)
                .or_else(|| unsupported_operation(op_str, node, scope, ctx))?;
            let a = eval_geo_idx(node, 0, scope, ctx, depth + 1);
            let b = eval_geo_idx(node, 1, scope, ctx, depth + 1);
            let c = eval_geo_idx(node, 2, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::IntegerMath { op, a, b, c }))
        }
        "FunctionNodeCompare" => {
            let op_str = node_prop_str(node, "operation", "GREATER_THAN");
            let op = CompareOp::from_blender_str(op_str)
                .or_else(|| unsupported_operation(op_str, node, scope, ctx))?;
            let a = eval_geo_socket_in(node, "A", 0, scope, ctx, depth + 1);
            let b = eval_geo_socket_in(node, "B", 1, scope, ctx, depth + 1);
            let epsilon = eval_geo_socket_in(node, "Epsilon", 12, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::CompareScalar { op, a, b, epsilon }))
        }
        "ShaderNodeMapRange" => {
            let value = eval_geo_socket_in(node, "Value", 0, scope, ctx, depth + 1);
            let from_min = eval_geo_socket_in(node, "From Min", 1, scope, ctx, depth + 1);
            let from_max = eval_geo_socket_in(node, "From Max", 2, scope, ctx, depth + 1);
            let to_min = eval_geo_socket_in(node, "To Min", 3, scope, ctx, depth + 1);
            let to_max = eval_geo_socket_in(node, "To Max", 4, scope, ctx, depth + 1);
            let steps = eval_geo_socket_in(node, "Steps", 5, scope, ctx, depth + 1);
            let interpolation = match node_prop_str(node, "interpolation_type", "LINEAR") {
                "STEPPED" => MapRangeInterp::Stepped,
                "SMOOTHSTEP" => MapRangeInterp::Smoothstep,
                "SMOOTHERSTEP" => MapRangeInterp::Smootherstep,
                _ => MapRangeInterp::Linear,
            };
            let clamp = node
                .properties
                .get("clamp")
                .is_none_or(SocketValue::as_bool);
            Some(ctx.prog.push(GeoInstr::MapRangeScalar {
                value,
                from_min,
                from_max,
                to_min,
                to_max,
                steps,
                interpolation,
                clamp,
            }))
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
        _ => lower_mix_or_ramp_node(node, scope, ctx, depth)
            .or_else(|| lower_vector_and_rotation_node(node, out_name, scope, ctx, depth)),
    }
}

fn unsupported_operation<T>(
    op: &str,
    node: &GraphNodeIr,
    scope: &TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
) -> Option<T> {
    ctx.diagnostics.push(CompilerDiagnostic {
        severity: DiagnosticSeverity::Error,
        tree: scope.tree.name.clone(),
        node: node.name.clone(),
        bl_idname: node.bl_idname.clone(),
        message: format!("unsupported operation {op:?}"),
    });
    None
}

fn lower_mix_or_ramp_node(
    node: &GraphNodeIr,
    scope: &mut TreeScope<'_>,
    ctx: &mut GeoLowerCtx<'_>,
    depth: usize,
) -> Option<GeoReg> {
    match node.bl_idname.as_str() {
        "ShaderNodeMix" => {
            let dt = node_prop_str(node, "data_type", "FLOAT");
            let clamp_factor = node
                .properties
                .get("clamp_factor")
                .is_none_or(SocketValue::as_bool);
            let factor = eval_geo_socket_in(node, "Factor", 0, scope, ctx, depth + 1);
            let a = eval_geo_socket_in(node, "A", 2, scope, ctx, depth + 1);
            let b = eval_geo_socket_in(node, "B", 3, scope, ctx, depth + 1);
            if dt == "VECTOR" || dt == "RGBA" {
                Some(ctx.prog.push(GeoInstr::MixVec3 {
                    factor,
                    a,
                    b,
                    clamp_factor,
                }))
            } else {
                Some(ctx.prog.push(GeoInstr::MixFloat {
                    factor,
                    a,
                    b,
                    clamp_factor,
                }))
            }
        }
        "ShaderNodeValToRGB" => {
            let factor = eval_geo_socket_in(node, "Fac", 0, scope, ctx, depth + 1);
            let ramp = node.color_ramp.clone().unwrap_or_else(|| ColorRampIr {
                interpolation: "LINEAR".to_string(),
                stops: Vec::new(),
            });
            Some(ctx.prog.push(GeoInstr::ColorRamp { factor, ramp }))
        }
        "ShaderNodeFloatCurve" => {
            let factor = eval_geo_socket_in(node, "Factor", 0, scope, ctx, depth + 1);
            let value = eval_geo_socket_in(node, "Value", 1, scope, ctx, depth + 1);
            let curve = node
                .curve_map
                .clone()
                .unwrap_or_else(|| CurveMapIr { curves: Vec::new() });
            Some(ctx.prog.push(GeoInstr::FloatCurve {
                factor,
                value,
                curve,
            }))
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
            Some(ctx.prog.push(GeoInstr::CombineXyz { x, y, z }))
        }
        "ShaderNodeSeparateXYZ" | "FunctionNodeSeparateColor" => {
            let vec = eval_geo_idx(node, 0, scope, ctx, depth + 1);
            let component = match out_name {
                "X" | "Red" => 0,
                "Y" | "Green" => 1,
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
        "FunctionNodeAlignRotationToVector" => {
            let axis = AlignAxis::from_blender_str(node_prop_str(node, "axis", "Z"));
            let pivot = AlignPivot::from_blender_str(node_prop_str(node, "pivot_axis", "AUTO"));
            let rotation = eval_geo_socket_optional(node, "Rotation", scope, ctx, depth + 1);
            let factor = if node.inputs.iter().any(|s| s.name == "Factor") {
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
        "ShaderNodeTexNoise" => {
            let vector = eval_geo_socket_optional(node, "Vector", scope, ctx, depth + 1);
            let scale = eval_geo_socket_in(node, "Scale", 2, scope, ctx, depth + 1);
            let detail = eval_geo_socket_in(node, "Detail", 3, scope, ctx, depth + 1);
            let roughness = eval_geo_socket_in(node, "Roughness", 4, scope, ctx, depth + 1);
            let lacunarity = eval_geo_socket_in(node, "Lacunarity", 5, scope, ctx, depth + 1);
            let color_output = out_name == "Color";
            Some(ctx.prog.push(GeoInstr::NoiseTexture3d {
                vector,
                scale,
                detail,
                roughness,
                lacunarity,
                color_output,
            }))
        }
        "ShaderNodeTexVoronoi" => {
            let vector = eval_geo_socket_optional(node, "Vector", scope, ctx, depth + 1);
            let scale = eval_geo_socket_in(node, "Scale", 2, scope, ctx, depth + 1);
            let randomness = eval_geo_socket_in(node, "Randomness", 5, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::VoronoiTexture3d {
                vector,
                scale,
                randomness,
            }))
        }
        "ShaderNodeTexWave" => {
            let vector = eval_geo_socket_optional(node, "Vector", scope, ctx, depth + 1);
            let scale = eval_geo_socket_in(node, "Scale", 1, scope, ctx, depth + 1);
            let distortion = eval_geo_socket_in(node, "Distortion", 2, scope, ctx, depth + 1);
            let detail = eval_geo_socket_in(node, "Detail", 3, scope, ctx, depth + 1);
            let kind = match node_prop_str(node, "wave_type", "BANDS") {
                "RINGS" => WaveKind::Rings,
                _ => WaveKind::Bands,
            };
            let profile = match node_prop_str(node, "wave_profile", "SIN") {
                "SAW" => WaveProfile::Saw,
                "TRI" => WaveProfile::Triangle,
                _ => WaveProfile::Sine,
            };
            Some(ctx.prog.push(GeoInstr::WaveTexture3d {
                vector,
                scale,
                distortion,
                detail,
                kind,
                profile,
            }))
        }
        "ShaderNodeTexChecker" => {
            let vector = eval_geo_socket_optional(node, "Vector", scope, ctx, depth + 1);
            let scale = eval_geo_socket_in(node, "Scale", 3, scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::CheckerTexture3d { vector, scale }))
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
                "SPHERICAL" => GradientKind::Spherical,
                "QUADRATIC_SPHERE" => GradientKind::QuadraticSphere,
                _ => GradientKind::Linear,
            };
            Some(ctx.prog.push(GeoInstr::GradientTexture3d { vector, kind }))
        }
        "ShaderNodeTexWhiteNoise" => {
            let vector = eval_geo_socket_optional(node, "Vector", scope, ctx, depth + 1);
            Some(ctx.prog.push(GeoInstr::WhiteNoise3d { vector }))
        }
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
        "GeometryNodeIndexSwitch" | "GeometryNodeMenuSwitch" => {
            let dt = node_prop_str(node, "data_type", "GEOMETRY");
            let index = eval_geo_idx(node, 0, scope, ctx, depth + 1);
            let mut branches = Vec::new();
            for i in 1..node.inputs.len() {
                branches.push(eval_geo_idx(node, i, scope, ctx, depth + 1));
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
