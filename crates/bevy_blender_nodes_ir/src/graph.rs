//! Node graph IR types shared across Blender `GeometryNodeTree` and `ShaderNodeTree` definitions.

use crate::drivers::ShaderSocketDriverIr;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Execution stage inferred by the cross-domain dependency analyzer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ExecStage {
    /// Static geometry, guide splines, folded constants, baked UV textures, and static mesh AO.
    CompileTime,
    /// Seed- and topology-dependent procedural mesh, curve, and scatter generation on CPU.
    CpuCreation,
    /// Dynamic vertex deformation (tail `SetPosition`, morph targets, `base_height`) on GPU.
    GpuVertex,
    /// Dynamic surface and coating OpenPBR `1.1.2` material evaluation on GPU.
    GpuFragment,
    /// External simulation/animation controls driving dynamic instance poses or GPU uniforms.
    Simulation,
}

/// High-level socket and parameter data type in Blender node interfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ValueType {
    /// Scalar `f32`.
    Float,
    /// Signed 32-bit integer `i32`.
    Int,
    /// Boolean flag `bool`.
    Bool,
    /// Three-component `f32` vector.
    Vec3,
    /// Four-component linear RGBA color.
    Color,
    /// 3D orientation (Euler/quaternion).
    Rotation,
    /// Column-major 4x4 transformation matrix.
    Matrix,
    /// Geometry stream (`Mesh`, `Curve`, `Points`, `Instances`).
    Geometry,
    /// Blender object reference.
    Object,
    /// Blender collection reference.
    Collection,
    /// Blender material reference.
    Material,
    /// Blender image reference.
    Image,
    /// UTF-8 string value.
    String,
    /// Integer-backed menu enum socket (`NodeSocketMenu`).
    Menu,
}

/// Untyped literal value stored on a Blender node socket or RNA property.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SocketValue {
    /// Boolean literal.
    Bool(bool),
    /// 32-bit signed integer literal.
    Int(i32),
    /// 32-bit floating-point literal.
    Float(f32),
    /// Three-component `f32` vector literal.
    Vec3([f32; 3]),
    /// Four-component `f32` color/vector literal.
    Vec4([f32; 4]),
    /// Sixteen-component column-major `f32` 4x4 matrix literal.
    Mat4([f32; 16]),
    /// UTF-8 string literal (or referenced datablock name).
    Str(String),
}

impl SocketValue {
    /// Coerces this socket value to a scalar `f32` following Blender's implicit socket conversions.
    pub fn as_f32(&self) -> f32 {
        match self {
            Self::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            Self::Int(i) => *i as f32,
            Self::Float(f) => *f,
            Self::Vec3(v) => (v[0] + v[1] + v[2]) / 3.0,
            Self::Vec4(v) => v[0],
            Self::Mat4(m) => m[0],
            Self::Str(_) => 0.0,
        }
    }

    /// Coerces this socket value to a signed 32-bit integer `i32`.
    pub fn as_i32(&self) -> i32 {
        match self {
            Self::Bool(b) => i32::from(*b),
            Self::Int(i) => *i,
            Self::Float(f) => *f as i32,
            Self::Vec3(v) => ((v[0] + v[1] + v[2]) / 3.0) as i32,
            Self::Vec4(v) => v[0] as i32,
            Self::Mat4(m) => m[0] as i32,
            Self::Str(_) => 0,
        }
    }

    /// Coerces this socket value to a boolean flag.
    pub fn as_bool(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::Int(i) => *i != 0,
            Self::Float(f) => *f != 0.0,
            Self::Vec3(v) => v[0] != 0.0 || v[1] != 0.0 || v[2] != 0.0,
            Self::Vec4(v) => v[0] != 0.0 || v[1] != 0.0 || v[2] != 0.0,
            Self::Mat4(m) => m.iter().any(|&v| v != 0.0),
            Self::Str(s) => !s.is_empty(),
        }
    }

    /// Coerces this socket value to a three-component `[f32; 3]` vector (broadcasting scalars).
    pub fn as_vec3(&self) -> [f32; 3] {
        match self {
            Self::Bool(b) => {
                let v = if *b { 1.0 } else { 0.0 };
                [v, v, v]
            }
            Self::Int(i) => {
                let v = *i as f32;
                [v, v, v]
            }
            Self::Float(f) => [*f, *f, *f],
            Self::Vec3(v) => *v,
            Self::Vec4(v) => [v[0], v[1], v[2]],
            Self::Mat4(m) => [m[12], m[13], m[14]],
            Self::Str(_) => [0.0, 0.0, 0.0],
        }
    }

    /// Borrows the inner string when this value is [`SocketValue::Str`].
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

/// Origin of an [`AssetInputIr`] on the exported Blender object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum InputSourceIr {
    /// Input socket declared on the root Geometry Nodes modifier interface.
    ModifierSocket {
        /// Blender socket identifier (e.g. `"Socket_2"`).
        identifier: String,
    },
    /// Custom property defined on the root object and referenced by F-Curve drivers.
    #[default]
    CustomProperty,
    /// Per-asset Blender timeline frame, introduced for a reachable Scene Time node or a driver
    /// that reads `frame`.
    SceneFrame,
}

/// Exposed parameter on a procedural asset (from a Geometry Nodes modifier interface
/// or a root custom property driving shaders, transforms, or shape keys).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetInputIr {
    /// Original human-readable name in Blender.
    pub name: String,
    /// Sanitized `snake_case` Rust struct field identifier.
    pub rust_ident: String,
    /// Optional UI panel title in Blender's modifier interface.
    pub panel: Option<String>,
    /// Data type of the parameter.
    pub value_type: ValueType,
    /// Default value recorded at export time.
    pub default_value: SocketValue,
    /// Optional lower UI bound.
    pub min_value: Option<f32>,
    /// Optional upper UI bound.
    pub max_value: Option<f32>,
    /// Tooltip/description string authored in Blender.
    pub description: String,
    /// Whether the socket is hidden in the modifier UI.
    pub hidden: bool,
    /// Where this input originated on the Blender asset.
    #[serde(default)]
    pub source: InputSourceIr,
}

impl AssetInputIr {
    /// Returns `true` when this input originates from a root object custom property.
    pub fn is_custom_property(&self) -> bool {
        matches!(self.source, InputSourceIr::CustomProperty)
    }
}

/// Serialized input or output socket on a [`GraphNodeIr`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeSocketIr {
    /// Persistent identifier within one direction of a node. Inputs and outputs may share an ID.
    pub identifier: String,
    /// Artist-facing label. Several sockets on the same node may share it.
    pub name: String,
    /// Blender socket RNA type (`NodeSocketFloat`, `NodeSocketGeometry`, etc.).
    pub bl_idname: String,
    /// Unconnected default literal value, if applicable.
    pub default_value: Option<SocketValue>,
}

/// Directed edge between two node sockets inside a [`GeoTreeIr`] or [`RawShaderTreeIr`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeLinkIr {
    /// Source node name.
    pub from_node: String,
    /// Source socket identifier.
    pub from_socket: String,
    /// Source socket display name.
    pub from_socket_name: String,
    /// Destination node name.
    pub to_node: String,
    /// Destination socket identifier.
    pub to_socket: String,
    /// Destination socket display name.
    pub to_socket_name: String,
    /// Zero-based link order on multi-input sockets (e.g. `GeometryNodeJoinGeometry`).
    pub multi_input_sort_id: u32,
}

/// Single stop inside a serialized Blender `ColorRamp` (`ShaderNodeValToRGB`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ColorRampStopIr {
    /// Stop position in `[0, 1]`.
    pub position: f32,
    /// Linear RGBA color `[r, g, b, a]`.
    pub color: [f32; 4],
}

/// Serialized `ColorRamp` payload attached to a `ShaderNodeValToRGB` [`GraphNodeIr`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColorRampIr {
    /// Blender interpolation mode (`"LINEAR"`, `"CONSTANT"`, `"EASE"`, `"B_SPLINE"`, `"CARDINAL"`).
    pub interpolation: String,
    /// Sorted color stops.
    pub stops: Vec<ColorRampStopIr>,
}

/// Serialized `CurveMapping` control points attached to float, vector and RGB curve nodes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CurveMapIr {
    /// Per-channel list of `[x, y]` control points (`curves[0]` for float curves).
    pub curves: Vec<Vec<[f32; 2]>>,
    /// Optional uniformly sampled channel tables from Blender including handle interpolation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tables: Vec<openpbr_core::curve::CurveTable>,
}

/// Dynamic socket item metadata for multi-item Blender 5.x nodes (`CaptureAttribute`,
/// `RepeatZone`, `IndexSwitch`, `MenuSwitch`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicItemIr {
    /// Socket identifier suffix or full identifier.
    pub identifier: String,
    /// User-defined item name.
    pub name: String,
    /// Blender data type (`"FLOAT"`, `"INT"`, `"BOOLEAN"`, `"FLOAT_VECTOR"`, `"GEOMETRY"`).
    pub data_type: String,
}

/// One serialized node inside a [`GeoTreeIr`] or [`RawShaderTreeIr`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphNodeIr {
    /// Unique node name within its parent tree.
    pub name: String,
    /// Optional artist label.
    pub label: String,
    /// Blender node RNA `bl_idname` (e.g. `"GeometryNodeExtrudeMesh"`, `"ShaderNodeBsdfPrincipled"`).
    pub bl_idname: String,
    /// Extracted non-socket RNA properties (e.g. `operation`, `data_type`, `domain`, `mode`).
    pub properties: BTreeMap<String, SocketValue>,
    /// Enabled input sockets in declaration order.
    pub inputs: Vec<NodeSocketIr>,
    /// Enabled output sockets in declaration order.
    pub outputs: Vec<NodeSocketIr>,
    /// Optional color ramp stops (`ShaderNodeValToRGB`).
    #[serde(default)]
    pub color_ramp: Option<ColorRampIr>,
    /// Optional curve mapping channels for float, vector or RGB curves.
    #[serde(default)]
    pub curve_map: Option<CurveMapIr>,
    /// Dynamic items for `CaptureAttribute`, `RepeatInput`/`RepeatOutput`, and `IndexSwitch`.
    #[serde(default)]
    pub dynamic_items: Vec<DynamicItemIr>,
    /// Paired zone output node name (set on `GeometryNodeRepeatInput`).
    #[serde(default)]
    pub paired_output_node: Option<String>,
}

/// Extracted Blender `GeometryNodeTree` (root modifier tree or nested `GeometryNodeGroup`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeoTreeIr {
    /// Datablock name of the `GeometryNodeTree`.
    pub name: String,
    /// Declared group interface inputs.
    pub interface_inputs: Vec<AssetInputIr>,
    /// All nodes inside the tree.
    pub nodes: Vec<GraphNodeIr>,
    /// All valid links inside the tree.
    pub links: Vec<NodeLinkIr>,
}

/// Extracted Blender `ShaderNodeTree` (material tree or reusable `ShaderNodeGroup`) prior to
/// lowering into [`openpbr_core::OpenPbrSurface`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawShaderTreeIr {
    /// Datablock name of the `ShaderNodeTree`.
    pub name: String,
    /// Group interface input sockets (populated for reusable `ShaderNodeGroup`s).
    pub interface_inputs: Vec<NodeSocketIr>,
    /// Group interface output sockets (populated for reusable `ShaderNodeGroup`s).
    pub interface_outputs: Vec<NodeSocketIr>,
    /// All shader nodes inside the tree.
    pub nodes: Vec<GraphNodeIr>,
    /// All valid links inside the tree.
    pub links: Vec<NodeLinkIr>,
    /// Legacy identity drivers keyed by `"<node>.<socket>"`. The suffix resolves to an
    /// identifier first and otherwise to a unique label. New exports should use [`Self::drivers`].
    #[serde(default)]
    pub driven_inputs: BTreeMap<String, String>,
    /// General expression-driven shader input sockets.
    #[serde(default)]
    pub drivers: Vec<ShaderSocketDriverIr>,
}
