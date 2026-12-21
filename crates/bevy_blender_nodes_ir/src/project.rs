//! Top-level asset-agnostic project IR ([`ProjectIr`], `.bbn.json`), mesh/curve geometry payloads,
//! prototype collection metadata, material definitions, and compiler diagnostics.

use crate::{
    drivers::{ModifierInputDriverIr, ObjectTransformDriverIr, ShapeKeyDriverIr},
    graph::{AssetInputIr, GeoTreeIr, RawShaderTreeIr, SocketValue},
    pack::IrIoError,
};
use openpbr_core::{OpenPbrSurface, WrapMode, expr::ExprGraph};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path};

/// Current `.bbn.json` schema version (`2`).
pub const BLENDER_NODES_IR_VERSION: u32 = 2;

/// Control point of a 3D cubic Bézier spline in authoring Z-up meters.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BezierPointIr {
    /// Knot position `[x, y, z]`.
    pub co: [f32; 3],
    /// Incoming cubic handle `[x, y, z]`.
    pub handle_left: [f32; 3],
    /// Outgoing cubic handle `[x, y, z]`.
    pub handle_right: [f32; 3],
    /// Left Bézier handle type (`FREE`, `AUTO`, `VECTOR`, `ALIGN`).
    #[serde(default)]
    pub handle_left_type: Option<String>,
    /// Right Bézier handle type (`FREE`, `AUTO`, `VECTOR`, `ALIGN`).
    #[serde(default)]
    pub handle_right_type: Option<String>,
    /// Control-point radius multiplier (default `1.0`).
    #[serde(default = "default_one")]
    pub radius: f32,
    /// Control-point twist tilt angle in radians (default `0.0`).
    #[serde(default)]
    pub tilt: f32,
}

const fn default_one() -> f32 {
    1.0
}

/// One cubic Bézier, NURBS, or polyline spline inside a [`CurveObjectIr`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BezierSplineIr {
    /// Blender spline type (`BEZIER`, `POLY`, `NURBS`, `CATMULL_ROM`).
    #[serde(default)]
    pub spline_type: Option<String>,
    /// Segment subdivision resolution (`resolution_u`).
    pub resolution_u: u32,
    /// Whether the spline forms a closed loop.
    pub cyclic: bool,
    /// NURBS spline order (`order_u`).
    #[serde(default)]
    pub order_u: Option<u32>,
    /// NURBS knot mode (`NORMAL`, `ENDPOINT`, `BEZIER`, `ENDPOINT_BEZIER`).
    #[serde(default)]
    pub knots_mode: Option<String>,
    /// Per-control-point NURBS rational weights.
    #[serde(default)]
    pub weights: Vec<f32>,
    /// Ordered control points.
    pub points: Vec<BezierPointIr>,
}

/// Extracted Blender `CURVE` datablock referenced by `GeometryNodeObjectInfo`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CurveObjectIr {
    /// Blender object name.
    pub name: String,
    /// All splines inside the curve datablock.
    pub splines: Vec<BezierSplineIr>,
}

const fn default_identity_mat4() -> [f32; 16] {
    [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ]
}

/// One layer inside a [`GreasePencilObjectIr`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GreasePencilLayerIr {
    /// Layer name.
    pub name: String,
    /// Layer opacity in `[0, 1]`.
    #[serde(default = "default_one")]
    pub opacity: f32,
    /// Column-major 4x4 layer local transform in authoring Z-up space.
    #[serde(default = "default_identity_mat4")]
    pub local_transform: [f32; 16],
    /// Strokes of the layer's active drawing.
    #[serde(default)]
    pub splines: Vec<BezierSplineIr>,
    /// Named stroke attributes (`Point` or `Curve` domain) on the active drawing.
    #[serde(default)]
    pub attributes: Vec<NamedAttributeIr>,
}

/// Extracted Blender `GREASEPENCIL` datablock referenced by `GeometryNodeObjectInfo` or as root.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GreasePencilObjectIr {
    /// Blender object or datablock name.
    pub name: String,
    /// Stroke depth order (`"2D"` or `"3D"`).
    #[serde(default)]
    pub depth_order: Option<String>,
    /// Ordered layers from bottom to top.
    #[serde(default)]
    pub layers: Vec<GreasePencilLayerIr>,
    /// Named attributes stored on the `LAYER` domain.
    #[serde(default)]
    pub attributes: Vec<NamedAttributeIr>,
}

/// Topological domain of a named attribute on a [`MeshIr`].
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
pub enum AttrDomainIr {
    /// Per-vertex / point domain (`POINT`).
    #[default]
    Point,
    /// Per-edge domain (`EDGE`).
    Edge,
    /// Per-polygon face domain (`FACE`).
    Face,
    /// Per-face-corner loop domain (`CORNER`).
    Corner,
    /// Per-instance domain (`INSTANCE`).
    Instance,
    /// One element per spline on the curve component (`CURVE`).
    Curve,
    /// One element per layer on the Grease Pencil component (`LAYER`).
    Layer,
}

/// Typed attribute column values serialized inside a [`NamedAttributeIr`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AttributeValuesIr {
    /// Scalar `f32` column.
    Float(Vec<f32>),
    /// Signed 32-bit integer column.
    Int(Vec<i32>),
    /// Boolean column.
    Bool(Vec<bool>),
    /// 2D `f32` vector column (e.g. UV maps).
    Vec2(Vec<[f32; 2]>),
    /// 3D `f32` vector column.
    Vec3(Vec<[f32; 3]>),
    /// 4D linear RGBA color column.
    Color(Vec<[f32; 4]>),
}

/// Named attribute column attached to a [`MeshIr`] on a specific [`AttrDomainIr`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NamedAttributeIr {
    /// Attribute name as authored in Blender.
    pub name: String,
    /// Topological domain on which values are stored.
    pub domain: AttrDomainIr,
    /// Column payload.
    pub values: AttributeValuesIr,
}

/// Full polygon mesh representation (used for the root modifier's input mesh and any external
/// `MESH` objects referenced via `GeometryNodeObjectInfo`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct MeshIr {
    /// Mesh datablock name.
    pub name: String,
    /// Authoring Z-up vertex positions in meters.
    pub positions: Vec<[f32; 3]>,
    /// Explicit undirected edge pairs `[v0, v1]`.
    #[serde(default)]
    pub edges: Vec<[u32; 2]>,
    /// Prefix-sum polygon corner offsets (`face_count + 1` elements when faces are present).
    #[serde(default)]
    pub face_offsets: Vec<u32>,
    /// Vertex indices for each polygon corner.
    #[serde(default)]
    pub face_corners: Vec<u32>,
    /// Active UV0 coordinates per polygon corner.
    #[serde(default)]
    pub corner_uvs: Vec<[f32; 2]>,
    /// Material slot index per polygon face.
    #[serde(default)]
    pub face_materials: Vec<u16>,
    /// Smooth-shading flag per polygon face.
    #[serde(default)]
    pub shade_smooth: Vec<bool>,
    /// Named attributes across `Point`, `Edge`, `Face`, and `Corner` domains.
    #[serde(default)]
    pub attributes: Vec<NamedAttributeIr>,
}

/// One mesh part inside a collection prototype entry (`PrototypeEntryIr`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrototypePartIr {
    /// Blender object name.
    pub name: String,
    /// Authoring Z-up translation relative to the referenced collection's instance offset.
    pub local_translation: [f32; 3],
    /// Local authoring Z-up extrinsic `XYZ` Euler rotation in radians.
    #[serde(default)]
    pub local_rotation_euler: [f32; 3],
    /// Local authoring Z-up scale `[sx, sy, sz]`.
    #[serde(default = "default_unit_scale")]
    pub local_scale: [f32; 3],
    /// Index into [`ProjectIr::materials`].
    pub material_index: u32,
    /// Mesh identifier inside the collection's `BBNDPK02` binary mesh pack.
    pub mesh_id: u32,
    /// F-Curve drivers controlling this part's local translation, rotation, scale, or visibility.
    #[serde(default)]
    pub transform_drivers: Vec<ObjectTransformDriverIr>,
    /// F-Curve drivers controlling this part's shape-key morph weights.
    #[serde(default)]
    pub shape_key_drivers: Vec<ShapeKeyDriverIr>,
}

const fn default_unit_scale() -> [f32; 3] {
    [1.0, 1.0, 1.0]
}

/// Origin and axes for local edits to a separated Collection Info child.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum PrototypePivotIr {
    /// The object's transform, including its current driver values.
    Object,
    /// Child collection origin relative to the referenced collection, in Blender Z-up meters.
    Collection([f32; 3]),
}

/// One selectable child entry inside a [`PrototypeCollectionIr`] (`CollectionInfo` + `Pick Instance`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrototypeEntryIr {
    /// Zero-based instance index matching Blender's `CollectionInfo` child ordering.
    pub index: u32,
    /// Child collection or child object name.
    pub name: String,
    /// Older schema 2 exports lack this field and use the library origin for local edits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot: Option<PrototypePivotIr>,
    /// Constituent mesh parts belonging to this entry.
    pub parts: Vec<PrototypePartIr>,
}

/// Extracted Blender `Collection` referenced by `GeometryNodeCollectionInfo`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrototypeCollectionIr {
    /// Blender collection datablock name.
    pub collection_name: String,
    /// Ordered selectable entries (`Separate Children`).
    pub entries: Vec<PrototypeEntryIr>,
    /// Relative filename of the `BBNDPK02` binary mesh pack stored alongside the `.bbn.json`.
    pub binary_pack_file: Option<String>,
}

/// Transparency mode extracted from a Blender material.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub enum AlphaModeIr {
    /// Fully opaque surface.
    #[default]
    Opaque,
    /// Binary alpha cutout at `cutoff`.
    Mask {
        /// Alpha threshold in `[0, 1]`.
        cutoff: f32,
    },
    /// Alpha-blended translucent surface.
    Blend,
}

/// One 2D image texture extracted from a `ShaderNodeTexImage` inside a [`MaterialIr`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaterialTextureSlotIr {
    /// `ShaderNodeTexImage` node name inside the material's shader tree.
    pub node_name: String,
    /// Original Blender `Image` datablock name.
    pub image_name: String,
    /// Relative PNG path inside the asset pack directory (e.g. `"textures/mat0_albedo.png"`).
    pub relative_path: String,
    /// `true` when the image uses an sRGB transfer curve; `false` for `Non-Color` / linear data.
    pub is_srgb: bool,
    /// Texture addressing mode (`REPEAT`, `EXTEND`, `MIRROR`).
    #[serde(default)]
    pub wrap: WrapMode,
}

/// Fixed hemisphere used to supplement a prototype's local AO bake after instancing.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DirectionalOcclusion {
    /// Unit world direction in Blender Z-up coordinates, including the node's Inside switch.
    pub direction: [f32; 3],
    /// Maximum ray length in world meters.
    pub distance: f32,
    /// Hemisphere sample count authored on the AO node.
    pub samples: u32,
}

/// Material definition inside a [`ProjectIr`], supporting Blender `ShaderNodeTree` graphs,
/// imported MaterialX `1.39` surfaces, and `Substansiate` OpenPBR `1.1.2` stacks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaterialIr {
    /// Material datablock name.
    pub name: String,
    /// Render both front and back faces (`!mat.use_backface_culling`).
    #[serde(default)]
    pub double_sided: bool,
    /// Surface transparency mode.
    #[serde(default)]
    pub alpha_mode: AlphaModeIr,
    /// All image textures referenced by `ShaderNodeTexImage` nodes in this material.
    #[serde(default)]
    pub textures: Vec<MaterialTextureSlotIr>,
    /// Raw Blender shader node tree (lowered to [`OpenPbrSurface`] during compilation).
    pub raw_blender_tree: Option<RawShaderTreeIr>,
    /// Pre-populated or lowered OpenPBR `1.1.2` surface.
    pub openpbr: Option<OpenPbrSurface>,
    /// Procedural expression graph paired with [`Self::openpbr`].
    pub expressions: Option<ExprGraph>,
}

/// Exported 2D image payload for Geometry Nodes (`GeometryNodeImageTexture`, `GeometryNodeImageInfo`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeoImageIr {
    /// Blender `Image` datablock name.
    pub name: String,
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Whether the source image can contain alpha.
    #[serde(default = "default_true")]
    pub has_alpha: bool,
    /// Blender `alpha_mode` (`STRAIGHT`, `PREMUL`, `CHANNEL_PACKED`, `NONE`).
    #[serde(default)]
    pub alpha_mode: String,
    /// True when the colorspace is non-color/data (so `alpha_mode` behaves as `CHANNEL_PACKED`).
    #[serde(default)]
    pub is_data: bool,
    /// Linear float RGBA pixels in Blender row-major bottom-to-top order (`width * height * 4`).
    #[serde(default)]
    pub pixels_rgba: Vec<f32>,
}

const fn default_true() -> bool {
    true
}

/// Exported bone pose/rest data for `GeometryNodeBoneInfo`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArmatureBoneIr {
    /// Evaluated pose matrix in armature space (`pchan.matrix`, column-major).
    pub pose_mat: [f32; 16],
    /// Rest pose matrix in armature space (`bone.matrix_local`, column-major).
    pub rest_mat: [f32; 16],
    /// Parent bone evaluated pose matrix (identity if root bone).
    #[serde(default = "default_identity_mat4")]
    pub parent_pose_mat: [f32; 16],
    /// Parent bone rest pose matrix (identity if root bone).
    #[serde(default = "default_identity_mat4")]
    pub parent_rest_mat: [f32; 16],
    /// Local bone transform properties matrix (`pchan.matrix_basis`, column-major).
    #[serde(default = "default_identity_mat4")]
    pub transform_pose: [f32; 16],
    /// Original rest length (`bone.length`).
    #[serde(default)]
    pub rest_length: f32,
}

/// Exported scene camera parameters for `GeometryNodeCameraInfo`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraInfoIr {
    /// Camera projection matrix (`winmat`, column-major).
    pub projection_matrix: [f32; 16],
    /// Perspective focal length in millimeters.
    pub focal_length: f32,
    /// Effective sensor size `[width, height]`.
    pub sensor: [f32; 2],
    /// Effective lens shift `[x, y]`.
    pub shift: [f32; 2],
    /// Near clipping distance.
    pub clip_start: f32,
    /// Far clipping distance.
    pub clip_end: f32,
    /// Depth-of-field focus distance.
    pub focus_distance: f32,
    /// Whether the camera uses orthographic projection.
    pub is_orthographic: bool,
    /// Orthographic scale.
    pub orthographic_scale: f32,
}

/// One glyph outline and advance width inside a [`FontAtlasIr`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FontGlyphIr {
    /// Horizontal advance width at `Size = 1.0`.
    pub advance: f32,
    /// Glyph Bézier/poly curve splines at `Size = 1.0` (`resolution_u = 12`).
    #[serde(default)]
    pub splines: Vec<BezierSplineIr>,
}

/// Exported font metrics and glyph outlines for `GeometryNodeStringToCurves`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FontAtlasIr {
    /// Blender `VectorFont` datablock name (e.g. `"Bfont Regular"`).
    pub name: String,
    /// Font ascent at `Size = 1.0`.
    pub ascent: f32,
    /// Font descent at `Size = 1.0`.
    pub descent: f32,
    /// Glyphs keyed by UTF-8 single-character string.
    #[serde(default)]
    pub glyphs: BTreeMap<String, FontGlyphIr>,
}

/// One modifier output attribute binding (`NodeGroupOutput` non-geometry socket written to a named attribute).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModifierOutputAttrIr {
    /// Output socket identifier on the root `NodeGroupOutput` (e.g. `"Output_2"`).
    pub socket_identifier: String,
    /// Target attribute name configured on the modifier (e.g. `"position"`, `"p"`, `"c"`).
    pub attribute_name: String,
    /// Target attribute domain configured on the interface socket.
    pub domain: AttrDomainIr,
    /// Value type of the output socket.
    pub value_type: crate::ValueType,
}

/// Top-level `bevy_blender_nodes` project IR bundle (`.bbn.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectIr {
    /// IR schema version ([`BLENDER_NODES_IR_VERSION`]).
    pub schema_version: u32,
    /// Exported asset name (from the root Blender object).
    pub asset_name: String,
    /// Optional Blender version string recorded during extraction.
    pub blender_version: Option<String>,
    /// Exposed modifier inputs and driven root custom properties.
    pub inputs: Vec<AssetInputIr>,
    /// Name of the root `GeometryNodeTree` in [`Self::geo_trees`].
    pub root_geo_tree: String,
    /// Root and nested `GeometryNodeTree` definitions keyed by tree name.
    pub geo_trees: BTreeMap<String, GeoTreeIr>,
    /// Reusable `ShaderNodeGroup` trees keyed by group name.
    #[serde(default)]
    pub shader_groups: BTreeMap<String, RawShaderTreeIr>,
    /// Ordered material table referenced by `material_index`.
    #[serde(default)]
    pub materials: Vec<MaterialIr>,
    /// Root object base mesh feeding `NodeGroupInput.Geometry` (if the root object is a `MESH`).
    #[serde(default)]
    pub input_mesh: Option<MeshIr>,
    /// Root object Grease Pencil datablock feeding `NodeGroupInput.Geometry` (if root is `GREASEPENCIL`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_grease_pencil: Option<GreasePencilObjectIr>,
    /// External `CURVE` objects referenced by `GeometryNodeObjectInfo`.
    #[serde(default)]
    pub referenced_curves: BTreeMap<String, CurveObjectIr>,
    /// External `MESH` objects referenced by `GeometryNodeObjectInfo`.
    #[serde(default)]
    pub referenced_meshes: BTreeMap<String, MeshIr>,
    /// External `GREASEPENCIL` objects referenced by `GeometryNodeObjectInfo`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub referenced_grease_pencils: BTreeMap<String, GreasePencilObjectIr>,
    /// Source object to modifier host transforms, stored column-major in authoring space.
    /// Required for `RELATIVE` Object Info. Original-space geometry remains in source space.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub object_relative_transforms: BTreeMap<String, [f32; 16]>,
    /// Source object world transforms (`object_to_world`), column-major in authoring space.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub object_world_transforms: BTreeMap<String, [f32; 16]>,
    /// Exported 2D images referenced by Geometry Nodes (`ImageTexture` / `ImageInfo`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub referenced_images: BTreeMap<String, GeoImageIr>,
    /// Exported armature bone tables keyed by armature object name -> bone name (`BoneInfo`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub referenced_armatures: BTreeMap<String, BTreeMap<String, ArmatureBoneIr>>,
    /// Exported camera parameters keyed by camera object name (`CameraInfo`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub referenced_cameras: BTreeMap<String, CameraInfoIr>,
    /// Name of the active scene camera object (`GeometryNodeInputActiveCamera`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_camera: Option<String>,
    /// Exported font metrics and glyph outlines keyed by Blender font name (`StringToCurves`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub referenced_fonts: BTreeMap<String, FontAtlasIr>,
    /// Collections referenced by `GeometryNodeCollectionInfo` keyed by collection name.
    #[serde(default)]
    pub collections: BTreeMap<String, PrototypeCollectionIr>,
    /// F-Curve drivers on the root object's own transform channels.
    #[serde(default)]
    pub root_drivers: Vec<ObjectTransformDriverIr>,
    /// F-Curve drivers feeding root Geometry Nodes modifier sockets.
    #[serde(default)]
    pub modifier_drivers: Vec<ModifierInputDriverIr>,
    /// Root modifier non-geometry outputs bound to named mesh/point attributes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modifier_outputs: Vec<ModifierOutputAttrIr>,
    /// Named preset parameter overrides.
    #[serde(default)]
    pub variants: BTreeMap<String, BTreeMap<String, SocketValue>>,
    /// Geometry Nodes modifier output sockets bound to named geometry attributes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub output_attributes: Vec<ModifierOutputAttrIr>,
}

/// Geometry Nodes modifier output socket bound to a named attribute in the host modifier panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModifierOutputAttrIr {
    /// Output socket identifier on `NodeGroupOutput`.
    pub socket_identifier: String,
    /// Target mesh/geometry attribute name.
    pub attribute_name: String,
    /// Attribute storage domain (`POINT`, `EDGE`, `FACE`, `CORNER`, `CURVE`, `INSTANCE`, `LAYER`).
    pub domain: String,
    /// Blender socket `bl_idname` or `data_type` (`NodeSocketFloat`, `NodeSocketBool`, ...).
    pub data_type: String,
}

impl ProjectIr {
    /// Creates a minimal empty [`ProjectIr`] for programmatic construction and unit tests.
    pub fn new(asset_name: impl Into<String>, root_geo_tree: impl Into<String>) -> Self {
        Self {
            schema_version: BLENDER_NODES_IR_VERSION,
            asset_name: asset_name.into(),
            blender_version: None,
            inputs: Vec::new(),
            root_geo_tree: root_geo_tree.into(),
            geo_trees: BTreeMap::new(),
            shader_groups: BTreeMap::new(),
            materials: Vec::new(),
            input_mesh: None,
            input_grease_pencil: None,
            referenced_curves: BTreeMap::new(),
            referenced_meshes: BTreeMap::new(),
            referenced_grease_pencils: BTreeMap::new(),
            object_relative_transforms: BTreeMap::new(),
            object_world_transforms: BTreeMap::new(),
            referenced_images: BTreeMap::new(),
            referenced_armatures: BTreeMap::new(),
            referenced_cameras: BTreeMap::new(),
            active_camera: None,
            referenced_fonts: BTreeMap::new(),
            collections: BTreeMap::new(),
            root_drivers: Vec::new(),
            modifier_drivers: Vec::new(),
            modifier_outputs: Vec::new(),
            variants: BTreeMap::new(),
            output_attributes: Vec::new(),
        }
    }

    /// Deserializes a [`ProjectIr`] from a `.bbn.json` file on disk.
    ///
    /// # Errors
    ///
    /// Returns [`IrIoError`] if reading or parsing `path` fails.
    pub fn load_json(path: &Path) -> Result<Self, IrIoError> {
        #[derive(Deserialize)]
        struct Header {
            schema_version: u32,
        }
        let bytes = fs::read(path)?;
        let header: Header = serde_json::from_slice(&bytes)?;
        if header.schema_version != BLENDER_NODES_IR_VERSION {
            return Err(IrIoError::UnsupportedSchema(header.schema_version));
        }
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// Serializes this [`ProjectIr`] as pretty-printed JSON to `path`.
    ///
    /// # Errors
    ///
    /// Returns [`IrIoError`] if serialization or writing `path` fails.
    pub fn save_json(&self, path: &Path) -> Result<(), IrIoError> {
        let text = serde_json::to_string_pretty(self)?;
        fs::write(path, text)?;
        Ok(())
    }

    /// Returns the primary [`PrototypeCollectionIr`] if the project references one.
    pub fn primary_collection(&self) -> Option<&PrototypeCollectionIr> {
        self.collections.values().next()
    }
}

/// Diagnostic level emitted during Geometry Nodes, Shader Nodes, or driver lowering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiagnosticSeverity {
    /// Fatal compilation error (unsupported node, out-of-profile Cycles BSDF, broken reference).
    Error,
    /// Non-fatal compiler warning.
    Warning,
    /// Informational note indicating a static procedural subgraph or AO query was baked at compile time.
    StaticBakeInfo,
}

/// Structured compiler diagnostic pinpointing a specific Blender node tree and node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompilerDiagnostic {
    /// Diagnostic severity.
    pub severity: DiagnosticSeverity,
    /// Name of the `GeometryNodeTree` or `ShaderNodeTree`.
    pub tree: String,
    /// Node name within [`Self::tree`].
    pub node: String,
    /// Blender `bl_idname` of the node.
    pub bl_idname: String,
    /// Actionable human-readable explanation.
    pub message: String,
}
