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

/// Current `.bbn.json` schema version (`4`).
pub const BLENDER_NODES_IR_VERSION: u32 = 4;

/// The oldest schema version that [`ProjectIr::load_json`] still reads. Schema 3 exports lack the
/// material slots of objects and the twist of curve objects.
pub const OLDEST_READABLE_IR_VERSION: u32 = 3;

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
    /// Normal mode (`Z_UP`); absent means `MINIMUM_TWIST`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal_mode: Option<String>,
}

/// Extracted Blender `CURVE` or `CURVES` datablock referenced by `GeometryNodeObjectInfo`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CurveObjectIr {
    /// Blender object name.
    pub name: String,
    /// All splines inside the curve datablock.
    pub splines: Vec<BezierSplineIr>,
    /// Index into [`ProjectIr::materials`] for each material slot. `0` is an empty slot.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub material_slots: Vec<u16>,
    /// Whether the curves have no `radius` attribute, as only a `CURVES` object can. The radii
    /// of the points then mean nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub without_radius: bool,
    /// Named attributes on the `Point` domain (one value per control point, splines in order)
    /// or the `Curve` domain (one value per spline).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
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

impl AttributeValuesIr {
    /// Number of values.
    pub(crate) const fn count(&self) -> usize {
        match self {
            Self::Float(v) => v.len(),
            Self::Int(v) => v.len(),
            Self::Bool(v) => v.len(),
            Self::Vec2(v) => v.len(),
            Self::Vec3(v) => v.len(),
            Self::Color(v) => v.len(),
        }
    }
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
    /// Index into [`ProjectIr::materials`] for each material slot of the mesh. `0` is an empty
    /// slot. Without this list, `face_materials` indexes the project's materials directly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material_slots: Option<Vec<u16>>,
    /// Material slot of each polygon face, which may lie past the last slot.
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

/// Direct children of a collection, in Blender's order, read by `GeometryNodeCollectionChildren`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionChildrenIr {
    /// Names of the child collections.
    pub collections: Vec<String>,
    /// Names of the objects linked directly to the collection.
    pub objects: Vec<String>,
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

/// Image sampled by geometry nodes (`Image Texture`, `Image Info`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeoImageIr {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Blender's float buffer: RGBA in scene-linear space, rows from bottom to top.
    pub pixels: Vec<f32>,
    /// Blender `alpha_mode` (`STRAIGHT`, `PREMUL`, `CHANNEL_PACKED`, `NONE`); images in a data
    /// color space are exported as `CHANNEL_PACKED`, as Blender treats them.
    pub alpha_mode: String,
    /// Whether the image has an alpha channel (`Image Info` `Has Alpha`).
    pub has_alpha: bool,
    /// Frame count reported by `Image Info` (1 for still images).
    pub frame_count: i32,
    /// Frame rate reported by `Image Info` (0 for still images).
    pub fps: f32,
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

/// How a material's `Material Output.Displacement` moves the surface (`Material.displacement_method`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DisplacementMethodIr {
    /// `Bump Only`: the displacement only perturbs the shading normal. Blender's default.
    Bump,
    /// `Displacement Only`: the vertices move.
    Displacement,
    /// `Displacement and Bump`: the vertices move, and finer detail bumps the normal.
    Both,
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
    /// Displacement method; `None` in exports made before it was recorded.
    #[serde(default)]
    pub displacement_method: Option<DisplacementMethodIr>,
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

/// Top-level `bevy_blender_nodes` project IR bundle (`.bbn.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectIr {
    /// IR schema version ([`BLENDER_NODES_IR_VERSION`]).
    pub schema_version: u32,
    /// Exported asset name (from the root Blender object).
    pub asset_name: String,
    /// Optional Blender version string recorded during extraction.
    pub blender_version: Option<String>,
    /// Timeline frame at which the asset was exported, including a fractional subframe. Older
    /// exports state it only on their Scene Time and Simulation nodes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene_frame: Option<f32>,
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
    /// External `CURVE` objects referenced by `GeometryNodeObjectInfo`.
    #[serde(default)]
    pub referenced_curves: BTreeMap<String, CurveObjectIr>,
    /// External `MESH` objects referenced by `GeometryNodeObjectInfo`.
    #[serde(default)]
    pub referenced_meshes: BTreeMap<String, MeshIr>,
    /// Geometry Nodes modifiers on objects referenced by `GeometryNodeObjectInfo`, keyed by
    /// object name: Object Info reads the object's evaluated geometry, so the modifier's tree
    /// runs on the exported object data.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub referenced_modifiers: BTreeMap<String, ObjectModifierIr>,
    /// Source object to modifier host transforms, stored column-major in authoring space.
    /// Required for `RELATIVE` Object Info. Original-space geometry remains in source space.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub object_relative_transforms: BTreeMap<String, [f32; 16]>,
    /// World matrices of objects referenced by `GeometryNodeObjectInfo`, stored column-major.
    /// They feed the `ORIGINAL` space `Transform`, `Location`, `Rotation` and `Scale` outputs.
    /// Empties appear here without geometry.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub object_world_transforms: BTreeMap<String, [f32; 16]>,
    /// Collections referenced by `GeometryNodeCollectionInfo` keyed by collection name.
    #[serde(default)]
    pub collections: BTreeMap<String, PrototypeCollectionIr>,
    /// Collection hierarchy read by `GeometryNodeCollectionChildren`, keyed by collection name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub collection_children: BTreeMap<String, CollectionChildrenIr>,
    /// Images read by geometry nodes, keyed by image name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub geo_images: BTreeMap<String, GeoImageIr>,
    /// Fonts read by `String to Curves`, keyed by font name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fonts: BTreeMap<String, crate::font::FontIr>,
    /// Grids of the `.vdb` files read by `GeometryNodeImportVDB`, keyed by absolute path, in
    /// file order.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub volume_files: BTreeMap<String, Vec<crate::grid::GridIr>>,
    /// F-Curve drivers on the root object's own transform channels.
    #[serde(default)]
    pub root_drivers: Vec<ObjectTransformDriverIr>,
    /// F-Curve drivers feeding root Geometry Nodes modifier sockets.
    #[serde(default)]
    pub modifier_drivers: Vec<ModifierInputDriverIr>,
    /// Named preset parameter overrides.
    #[serde(default)]
    pub variants: BTreeMap<String, BTreeMap<String, SocketValue>>,
    /// Modifier output attributes: root group output fields the modifier stores on its result.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub output_attributes: Vec<OutputAttributeIr>,
}

/// The enabled Geometry Nodes modifier of an object read by `GeometryNodeObjectInfo`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectModifierIr {
    /// Name of the modifier's `GeometryNodeTree` in [`ProjectIr::geo_trees`].
    pub tree: String,
    /// The tree's non-geometry inputs with this modifier's values.
    pub inputs: Vec<AssetInputIr>,
}

/// One modifier output attribute: the field on a root group output socket, stored under
/// `attribute_name` on `domain` of the modifier's result (Blender's "Output Attributes" panel).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputAttributeIr {
    /// Persistent identifier of the root `NodeGroupOutput` input socket, e.g. `Output_2`.
    pub identifier: String,
    /// Attribute name the modifier writes.
    pub attribute_name: String,
    /// Domain from the interface socket's `attribute_domain`.
    pub domain: AttrDomainIr,
    /// Interface socket type, e.g. `NodeSocketBool`.
    pub socket_type: String,
}

impl ProjectIr {
    /// Creates a minimal empty [`ProjectIr`] for programmatic construction and unit tests.
    pub fn new(asset_name: impl Into<String>, root_geo_tree: impl Into<String>) -> Self {
        Self {
            schema_version: BLENDER_NODES_IR_VERSION,
            asset_name: asset_name.into(),
            blender_version: None,
            scene_frame: None,
            inputs: Vec::new(),
            root_geo_tree: root_geo_tree.into(),
            geo_trees: BTreeMap::new(),
            shader_groups: BTreeMap::new(),
            materials: Vec::new(),
            input_mesh: None,
            referenced_curves: BTreeMap::new(),
            referenced_meshes: BTreeMap::new(),
            referenced_modifiers: BTreeMap::new(),
            object_relative_transforms: BTreeMap::new(),
            object_world_transforms: BTreeMap::new(),
            collections: BTreeMap::new(),
            collection_children: BTreeMap::new(),
            geo_images: BTreeMap::new(),
            fonts: BTreeMap::new(),
            volume_files: BTreeMap::new(),
            root_drivers: Vec::new(),
            modifier_drivers: Vec::new(),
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
        let readable = OLDEST_READABLE_IR_VERSION..=BLENDER_NODES_IR_VERSION;
        if !readable.contains(&header.schema_version) {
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
