#![doc = include_str!("../README.md")]

pub mod drivers;
pub mod font;
pub mod graph;
pub mod grid;
mod mesh_check;
pub mod pack;
pub mod project;

pub use drivers::{
    DriverBinOp, DriverCmpOp, DriverExprIr, DriverFunc, DriverParseError, ModifierInputDriverIr,
    ObjectTransformDriverIr, ShaderSocketDriverIr, ShapeKeyDriverIr, TransformChannelIr,
    parse_driver_expr,
};
pub use font::{FontIr, GlyphIr};
pub use graph::{
    AssetInputIr, ColorRampIr, ColorRampStopIr, CurveMapIr, DynamicItemIr, ExecStage, GeoTreeIr,
    GraphNodeIr, InputSourceIr, NodeLinkIr, NodeSocketIr, RawShaderTreeIr, SocketValue, ValueType,
};
pub use grid::GridIr;
pub use mesh_check::InvalidMesh;
pub use pack::{
    AttributeFormatIr, IrIoError, PACK_MAGIC, PackedMesh, PackedMorphTarget, PackedVertexAttribute,
    load_mesh_pack, save_mesh_pack,
};
pub use project::{
    AlphaModeIr, AttrDomainIr, AttributeValuesIr, BLENDER_NODES_IR_VERSION, BezierPointIr,
    BezierSplineIr, CollectionChildrenIr, CompilerDiagnostic, CurveObjectIr, DiagnosticSeverity,
    DirectionalOcclusion, DisplacementMethodIr, GeoImageIr, MaterialIr, MaterialTextureSlotIr,
    MeshIr, NamedAttributeIr, OLDEST_READABLE_IR_VERSION, ObjectModifierIr, OutputAttributeIr,
    ProjectIr, PrototypeCollectionIr, PrototypeEntryIr, PrototypePartIr, PrototypePivotIr,
};
