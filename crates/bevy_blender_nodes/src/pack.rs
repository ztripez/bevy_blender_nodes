//! Static asset context, embedded material/texture metadata, `BBNDPK02` pack loading, and
//! scene assembly from [`GeoData`] and F-Curve drivers.

use crate::{mesh::packed_mesh_to_bevy_mesh, occlusion::OcclusionData, runtime::CompiledNodeAsset};
use anyhow::Context;
use bevy::{
    asset::{Handle, RenderAssetUsages},
    camera::visibility::Visibility,
    color::Color,
    image::{Image, ImageAddressMode, ImageSampler, ImageSamplerDescriptor},
    material::{AlphaMode, OpaqueRendererMethod},
    mesh::Mesh,
    pbr::StandardMaterial,
    prelude::{Resource, Transform, World},
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use bevy_blender_nodes_core::{
    AttrValue, CollectionEdits, CoordSpace, EvaluatedCurve, GeoData, InstanceSource,
    TriangulatedMeshPart, blender_mat4_to_bevy_trs, zup_trs_to_mat4,
};
use bevy_blender_nodes_ir::{
    AlphaModeIr, CurveObjectIr, GeoImageIr, MeshIr, ObjectTransformDriverIr, PrototypeCollectionIr,
    PrototypePartIr, PrototypePivotIr, TransformChannelIr, pack::decode_mesh_pack,
};
use bevy_math::{Mat4, Vec3};
use openpbr_core::WrapMode;
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    fs,
    marker::PhantomData,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

/// Filesystem configuration pointing [`crate::CompiledNodePlugin`] to an extracted asset pack
/// directory (containing `prototypes.pack` and `textures/*.png`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetPackConfig {
    /// Directory containing binary mesh packs and texture PNGs.
    pub pack_dir: PathBuf,
}

impl AssetPackConfig {
    /// Wraps `pack_dir` into an [`AssetPackConfig`].
    pub fn new(pack_dir: impl Into<PathBuf>) -> Self {
        Self {
            pack_dir: pack_dir.into(),
        }
    }
}

/// Compile-time baked RGBA8 image payload embedded directly in [`EmbeddedTextureSlot`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmbeddedBakedImage {
    /// Texture width in texels.
    pub width: u32,
    /// Texture height in texels.
    pub height: u32,
    /// Row-major RGBA8 bytes (`width * height * 4`).
    pub rgba8: Vec<u8>,
}

/// Metadata for a 2D image texture slot on [`EmbeddedMaterialMeta`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmbeddedTextureSlot {
    /// Logical slot identifier (`ShaderNodeTexImage` node name or compile-time bake key).
    pub key: String,
    /// Relative PNG path inside the asset pack directory (empty when purely embedded).
    #[serde(default)]
    pub relative_path: String,
    /// `true` for sRGB color data; `false` for linear data (normals, roughness, data maps).
    pub is_srgb: bool,
    /// Sampler wrap mode (`Repeat`, `Clamp`, `Mirror`).
    #[serde(default)]
    pub wrap: WrapMode,
    /// Optional compile-time baked RGBA8 texels (used when static UV subgraphs are folded).
    #[serde(default)]
    pub embedded_baked: Option<EmbeddedBakedImage>,
}

const fn default_rgba_white() -> [f32; 4] {
    [1.0, 1.0, 1.0, 1.0]
}

const fn default_half() -> f32 {
    0.5
}

/// Material metadata embedded in a compiled asset plugin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmbeddedMaterialMeta {
    /// Material name as authored in Blender.
    pub name: String,
    /// Render both front and back faces.
    #[serde(default)]
    pub double_sided: bool,
    /// Transparency mode (`Opaque`, `Mask`, `Blend`).
    #[serde(default)]
    pub alpha_mode: AlphaModeIr,
    /// Constant base-color factor `[r, g, b, a]` on `StandardMaterial`.
    #[serde(default = "default_rgba_white")]
    pub base_color_factor: [f32; 4],
    /// Default perceptual roughness on `StandardMaterial` (`1.0` when `orm_texture` is present).
    #[serde(default = "default_half")]
    pub roughness_factor: f32,
    /// Default metallic factor on `StandardMaterial` (`1.0` when `orm_texture` is present).
    #[serde(default)]
    pub metallic_factor: f32,
    /// Enables Bevy's clearcoat pipeline for surfaces with a constant or driven coat.
    #[serde(default)]
    pub clearcoat_factor: f32,
    /// Enables Bevy's specular transmission pipeline for glass-like surfaces.
    #[serde(default)]
    pub specular_transmission_factor: f32,
    /// Enables Bevy's diffuse transmission pipeline for subsurface surfaces.
    #[serde(default)]
    pub diffuse_transmission_factor: f32,
    /// Enables Bevy's anisotropic lighting.
    #[serde(default)]
    pub anisotropy_factor: f32,
    /// Optional `StandardMaterial::base_color_texture` slot.
    #[serde(default)]
    pub base_color_texture: Option<EmbeddedTextureSlot>,
    /// Optional packed occlusion-roughness-metallic texture slot.
    #[serde(default)]
    pub orm_texture: Option<EmbeddedTextureSlot>,
    /// Optional tangent-space normal map slot (`StandardMaterial::normal_map_texture`).
    #[serde(default)]
    pub normal_map_texture: Option<EmbeddedTextureSlot>,
    /// Optional emissive texture slot (`StandardMaterial::emissive_texture`).
    #[serde(default)]
    pub emissive_texture: Option<EmbeddedTextureSlot>,
    /// Auxiliary 2D textures bound on `A::MaterialExt` (`@binding(101..)`).
    #[serde(default)]
    pub extra_textures: Vec<EmbeddedTextureSlot>,
}

/// JSON-serializable static asset payload embedded inside a generated plugin crate.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EmbeddedStaticPayload {
    /// External `CURVE` objects referenced by `GeometryNodeObjectInfo`.
    #[serde(default)]
    pub referenced_curves: BTreeMap<String, CurveObjectIr>,
    /// External `MESH` objects referenced by `GeometryNodeObjectInfo`.
    #[serde(default)]
    pub referenced_meshes: BTreeMap<String, MeshIr>,
    /// Root modifier's base input mesh (`NodeGroupInput.Geometry`).
    #[serde(default)]
    pub input_mesh: Option<MeshIr>,
    /// Prototype collections referenced by `GeometryNodeCollectionInfo`.
    #[serde(default)]
    pub collections: BTreeMap<String, PrototypeCollectionIr>,
    /// Ordered material descriptors matching `material_index`.
    #[serde(default)]
    pub materials_meta: Vec<EmbeddedMaterialMeta>,
    /// F-Curve transform drivers authored on the root Blender object.
    #[serde(default)]
    pub root_drivers: Vec<ObjectTransformDriverIr>,
    /// Images sampled by geometry `Image Texture` nodes.
    #[serde(default)]
    pub geo_images: BTreeMap<String, GeoImageIr>,
    /// Glyph tables of the fonts read by `String to Curves`.
    #[serde(default)]
    pub fonts: BTreeMap<String, bevy_blender_nodes_ir::FontIr>,
    /// Grids of the `.vdb` files read by `Import VDB`, keyed by path.
    #[serde(default)]
    pub volume_files: BTreeMap<String, Vec<bevy_blender_nodes_ir::GridIr>>,
}

/// Pre-parsed static geometry, prototype collection tables, material metadata, and root drivers
/// shared across all instances of a [`CompiledNodeAsset`].
#[derive(Debug, Default)]
pub struct StaticAssetContext {
    /// Pre-discretized referenced `CURVE` objects keyed by Blender object name.
    pub referenced_curves: BTreeMap<String, Arc<EvaluatedCurve>>,
    /// Referenced `MESH` objects keyed by Blender object name.
    pub referenced_meshes: BTreeMap<String, MeshIr>,
    /// Root object base mesh feeding `NodeGroupInput.Geometry`.
    pub input_mesh: Option<MeshIr>,
    /// Prototype collections keyed by Blender collection name.
    pub collections: BTreeMap<String, PrototypeCollectionIr>,
    /// Ordered material metadata.
    pub materials_meta: Vec<EmbeddedMaterialMeta>,
    /// Root object F-Curve transform drivers.
    pub root_drivers: Vec<ObjectTransformDriverIr>,
    /// Images sampled by geometry `Image Texture` nodes, keyed by image name.
    pub geo_images: BTreeMap<String, GeoImageIr>,
    /// Glyph tables of the fonts read by `String to Curves`, keyed by font name.
    pub fonts: BTreeMap<String, bevy_blender_nodes_ir::FontIr>,
    /// Volumes of the `.vdb` files read by `Import VDB`, keyed by path.
    pub volume_files: BTreeMap<String, Arc<GeoData>>,
    /// The input mesh and referenced meshes as geometry, converted on first use.
    pub converted: ConvertedMeshes,
}

/// Meshes of a [`StaticAssetContext`] that an evaluation has converted to [`GeoData`]. Every
/// evaluation of the asset shares them.
#[derive(Debug, Default)]
pub struct ConvertedMeshes {
    input: OnceLock<Arc<GeoData>>,
    objects: Mutex<BTreeMap<String, Arc<GeoData>>>,
}

impl StaticAssetContext {
    /// Parses an [`EmbeddedStaticPayload`] JSON string and pre-evaluates all static Bézier curves.
    ///
    /// # Errors
    ///
    /// Returns [`serde_json::Error`] if `json_str` is malformed.
    pub fn from_embedded_json(json_str: &str) -> Result<Self, serde_json::Error> {
        let payload: EmbeddedStaticPayload = serde_json::from_str(json_str)?;
        let referenced_curves = payload
            .referenced_curves
            .into_iter()
            .map(|(k, v)| (k, Arc::new(EvaluatedCurve::from_ir(&v))))
            .collect();
        Ok(Self {
            referenced_curves,
            referenced_meshes: payload.referenced_meshes,
            input_mesh: payload.input_mesh,
            collections: payload.collections,
            materials_meta: payload.materials_meta,
            root_drivers: payload.root_drivers,
            geo_images: payload.geo_images,
            fonts: payload.fonts,
            // The compiler checked that every exported grid converts.
            volume_files: payload
                .volume_files
                .iter()
                .map(|(path, grids)| {
                    let geo =
                        bevy_blender_nodes_core::grid::volume_from_ir(grids).unwrap_or_default();
                    (path.clone(), Arc::new(geo))
                })
                .collect(),
            converted: ConvertedMeshes::default(),
        })
    }

    /// The glyph table of a font read by `String to Curves`.
    pub fn font(&self, name: &str) -> Option<&bevy_blender_nodes_ir::FontIr> {
        self.fonts.get(name)
    }

    /// The volume `Import VDB` reads from `path`, or an empty geometry.
    pub fn volume_file(&self, path: &str) -> Arc<GeoData> {
        self.volume_files.get(path).cloned().unwrap_or_default()
    }

    /// Returns the root object's base [`GeoData`] feeding `NodeGroupInput.Geometry`.
    pub fn input_geo(&self) -> Arc<GeoData> {
        let geometry = self.converted.input.get_or_init(|| {
            Arc::new(
                self.input_mesh
                    .as_ref()
                    .map_or_else(GeoData::default, GeoData::from_mesh_ir),
            )
        });
        Arc::clone(geometry)
    }

    /// Resolves a `GeometryNodeObjectInfo` reference by object name (checking curves, then meshes).
    pub fn object_geo(&self, name: &str) -> Arc<GeoData> {
        if let Some(curve) = self.referenced_curves.get(name) {
            return Arc::new(GeoData::from_curves(Arc::clone(curve)));
        }
        let Some(mesh) = self.referenced_meshes.get(name) else {
            return Arc::default();
        };
        // A panic during a conversion leaves the map without that entry, so it stays usable.
        let mut objects = self
            .converted
            .objects
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(geometry) = objects.get(name) {
            return Arc::clone(geometry);
        }
        let geometry = Arc::new(GeoData::from_mesh_ir(mesh));
        objects.insert(name.to_owned(), Arc::clone(&geometry));
        geometry
    }

    /// Resolves a `GeometryNodeCollectionInfo` reference into a [`GeoData`] collection stream.
    pub fn collection_geo(&self, name: &str) -> GeoData {
        self.collection_instances(name, false)
    }

    /// Resolve a packed collection in the requested Collection Info grouping mode.
    pub fn collection_instances(&self, name: &str, separate_children: bool) -> GeoData {
        let count = self
            .collections
            .get(name)
            .map_or(0, |col| col.entries.len());
        GeoData::from_collection(name, count, separate_children)
    }

    /// Evaluates [`Self::root_drivers`] into an authoring Z-up 4×4 matrix (`None` if hidden by a
    /// visibility driver).
    pub fn eval_root_mat4(&self, param_lookup: &dyn Fn(&str) -> f32) -> Option<Mat4> {
        let mut loc = [0.0_f32; 3];
        let mut rot = [0.0_f32; 3];
        let mut scale = [1.0_f32; 3];
        if !apply_transform_drivers(
            &self.root_drivers,
            param_lookup,
            &mut loc,
            &mut rot,
            &mut scale,
        ) {
            return None;
        }
        Some(zup_trs_to_mat4(
            Vec3::from_array(loc),
            Vec3::from_array(rot),
            Vec3::from_array(scale),
        ))
    }

    /// Converts an evaluated [`GeoData`] output stream (combining `CollectionInfo` instances,
    /// inline procedural instances, and/or direct polygon faces) plus F-Curve drivers into a
    /// Bevy-ready [`EvaluatedSceneOutput`].
    pub fn assemble_scene_output(
        &self,
        output_geo: impl Into<Arc<GeoData>>,
        param_lookup: &dyn Fn(&str) -> f32,
        morph_target_names: &[&str],
    ) -> EvaluatedSceneOutput {
        self.assemble_scene_output_with_tangent_mask(
            output_geo,
            param_lookup,
            morph_target_names,
            &[],
        )
    }

    /// Assembles a generated scene using per-material tangent requirements for procedural
    /// geometry, including inline instances. Missing material entries request full tangents.
    /// Packed prototypes retain their authored vertex data.
    pub fn assemble_scene_output_with_tangent_mask(
        &self,
        output_geo: impl Into<Arc<GeoData>>,
        param_lookup: &dyn Fn(&str) -> f32,
        morph_target_names: &[&str],
        tangent_mask: &[bool],
    ) -> EvaluatedSceneOutput {
        let output_geo = output_geo.into();
        let Some(root_mat4) = self.eval_root_mat4(param_lookup) else {
            return EvaluatedSceneOutput {
                procedural_meshes: Vec::new(),
                placed_parts: Vec::new(),
                output_geo,
            };
        };

        let mut procedural_meshes: Vec<TriangulatedMeshPart> = Vec::new();
        let mut placed_parts: Vec<EvaluatedPartInstance> = Vec::new();
        let mut inline_cache: BTreeMap<usize, Vec<(usize, u32)>> = BTreeMap::new();

        let mut pending: Vec<_> = output_geo
            .instances
            .iter()
            .rev()
            .map(|i| (root_mat4, i, BTreeMap::new()))
            .collect();
        while let Some((parent, inst, mut attrs)) = pending.pop() {
            attrs.extend(inst.attributes.clone());
            let inst_mat4 = parent
                * zup_trs_to_mat4(inst.position_zup, inst.rotation_euler_zup, inst.scale_zup);
            match &inst.source {
                InstanceSource::CollectionEntry {
                    collection,
                    entry_index,
                    local_edits,
                } => {
                    let col_opt = collection.as_deref().and_then(|n| self.collections.get(n));
                    let Some(col_ir) = col_opt else {
                        continue;
                    };
                    if col_ir.entries.is_empty() {
                        continue;
                    }
                    let idx = entry_index.rem_euclid(col_ir.entries.len() as i32) as usize;
                    let entry = &col_ir.entries[idx];
                    let (parent, object_edit) =
                        collection_transforms(inst_mat4, entry.pivot, local_edits.as_deref());
                    for part in &entry.parts {
                        placed_parts.push(eval_collection_part_instance(
                            part,
                            parent,
                            object_edit,
                            &attrs,
                            param_lookup,
                            morph_target_names,
                        ));
                    }
                }
                InstanceSource::InlineGeometry(geo_arc) => {
                    append_inline_geo_instance(
                        geo_arc,
                        inst_mat4,
                        &attrs,
                        tangent_mask,
                        &mut inline_cache,
                        &mut procedural_meshes,
                        &mut placed_parts,
                    );
                    pending.extend(
                        geo_arc
                            .instances
                            .iter()
                            .rev()
                            .map(|i| (inst_mat4, i, attrs.clone())),
                    );
                }
            }
        }

        if output_geo.points.face_count() > 0 {
            let (tf, vis) = mat4_to_bevy_transform_vis(root_mat4);
            for part in output_geo.triangulate_with_tangent_mask(CoordSpace::BevyYUp, tangent_mask)
            {
                let mat_idx = u32::from(part.material_index);
                let proc_idx = procedural_meshes.len();
                procedural_meshes.push(part);
                placed_parts.push(EvaluatedPartInstance {
                    name: format!("procedural_{proc_idx}"),
                    mesh_source: EvaluatedMeshSource::ProceduralMesh(proc_idx),
                    material_index: mat_idx,
                    transform: tf,
                    visibility: vis,
                    morph_weights: [0.0; 4],
                    instance_attributes: BTreeMap::new(),
                });
            }
        }

        EvaluatedSceneOutput {
            procedural_meshes,
            placed_parts,
            output_geo,
        }
    }
}

fn mat4_to_bevy_transform_vis(mat_zup: Mat4) -> (Transform, Visibility) {
    match blender_mat4_to_bevy_trs(mat_zup) {
        Some((translation, rotation, scale)) => (
            Transform {
                translation,
                rotation,
                scale,
            },
            Visibility::Inherited,
        ),
        None => (Transform::default(), Visibility::Hidden),
    }
}

fn append_inline_geo_instance(
    geo_arc: &Arc<GeoData>,
    inst_mat4: Mat4,
    inst_attrs: &BTreeMap<String, AttrValue>,
    tangent_mask: &[bool],
    inline_cache: &mut BTreeMap<usize, Vec<(usize, u32)>>,
    procedural_meshes: &mut Vec<TriangulatedMeshPart>,
    placed_parts: &mut Vec<EvaluatedPartInstance>,
) {
    let key = Arc::as_ptr(geo_arc) as usize;
    let slices = inline_cache
        .entry(key)
        .or_insert_with(|| {
            let parts = geo_arc.triangulate_with_tangent_mask(CoordSpace::BevyYUp, tangent_mask);
            let mut indices = Vec::with_capacity(parts.len());
            for p in parts {
                let mat_idx = u32::from(p.material_index);
                let proc_idx = procedural_meshes.len();
                procedural_meshes.push(p);
                indices.push((proc_idx, mat_idx));
            }
            indices
        })
        .clone();

    let (tf, vis) = mat4_to_bevy_transform_vis(inst_mat4);
    for (proc_idx, mat_idx) in slices {
        placed_parts.push(EvaluatedPartInstance {
            name: format!("inline_{proc_idx}"),
            mesh_source: EvaluatedMeshSource::ProceduralMesh(proc_idx),
            material_index: mat_idx,
            transform: tf,
            visibility: vis,
            morph_weights: [0.0; 4],
            instance_attributes: inst_attrs.clone(),
        });
    }
}

fn apply_transform_drivers(
    drivers: &[ObjectTransformDriverIr],
    param_lookup: &dyn Fn(&str) -> f32,
    loc: &mut [f32; 3],
    rot: &mut [f32; 3],
    scale: &mut [f32; 3],
) -> bool {
    for drv in drivers {
        let val = drv.expr.eval_with(&drv.variables, param_lookup);
        match drv.channel {
            TransformChannelIr::Location => {
                if let Some(slot) = loc.get_mut(drv.axis as usize) {
                    *slot = val;
                }
            }
            TransformChannelIr::RotationEuler => {
                if let Some(slot) = rot.get_mut(drv.axis as usize) {
                    *slot = val;
                }
            }
            TransformChannelIr::Scale => {
                if let Some(slot) = scale.get_mut(drv.axis as usize) {
                    *slot = val;
                }
            }
            TransformChannelIr::HideViewport => {
                if val.abs() >= 0.5 {
                    return false;
                }
            }
        }
    }
    true
}

/// Split local edits between the shared parent and each object's driven frame.
fn collection_transforms(
    placement: Mat4,
    pivot: Option<PrototypePivotIr>,
    edits: Option<&CollectionEdits>,
) -> (Mat4, Option<&CollectionEdits>) {
    let Some(edits) = edits else {
        return (placement, None);
    };
    match pivot {
        Some(PrototypePivotIr::Object) => (placement, Some(edits)),
        Some(PrototypePivotIr::Collection(origin)) => {
            let p = Vec3::from_array(origin);
            let around_origin = edits.apply(p, Vec3::ZERO, Vec3::ONE) * Mat4::from_translation(-p);
            (placement * around_origin, None)
        }
        None => (
            placement * edits.apply(Vec3::ZERO, Vec3::ZERO, Vec3::ONE),
            None,
        ),
    }
}

fn eval_collection_part_instance(
    part: &PrototypePartIr,
    inst_mat4: Mat4,
    object_edit: Option<&CollectionEdits>,
    inst_attrs: &BTreeMap<String, AttrValue>,
    param_lookup: &dyn Fn(&str) -> f32,
    morph_target_names: &[&str],
) -> EvaluatedPartInstance {
    let mut loc = part.local_translation;
    let mut rot = part.local_rotation_euler;
    let mut scale = part.local_scale;
    let visible = apply_transform_drivers(
        &part.transform_drivers,
        param_lookup,
        &mut loc,
        &mut rot,
        &mut scale,
    );

    let mut morph_weights = [0.0_f32; 4];
    for sk in &part.shape_key_drivers {
        if let Some(slot) = morph_target_names
            .iter()
            .take(4)
            .position(|&n| n == sk.shape_key_name)
        {
            morph_weights[slot] = sk
                .expr
                .eval_with(&sk.variables, param_lookup)
                .clamp(0.0, 1.0);
        }
    }

    let (transform, visibility) = if visible {
        let (loc, rot, scale) = (
            Vec3::from_array(loc),
            Vec3::from_array(rot),
            Vec3::from_array(scale),
        );
        let local = match object_edit {
            Some(edits) => edits.apply(loc, rot, scale),
            None => zup_trs_to_mat4(loc, rot, scale),
        };
        let world_zup = inst_mat4 * local;
        match blender_mat4_to_bevy_trs(world_zup) {
            Some((translation, rotation, sc)) => (
                Transform {
                    translation,
                    rotation,
                    scale: sc,
                },
                Visibility::Inherited,
            ),
            None => (Transform::default(), Visibility::Hidden),
        }
    } else {
        (Transform::default(), Visibility::Hidden)
    };

    EvaluatedPartInstance {
        name: part.name.clone(),
        mesh_source: EvaluatedMeshSource::PackedMesh(part.mesh_id),
        material_index: part.material_index,
        transform,
        visibility,
        morph_weights,
        instance_attributes: inst_attrs.clone(),
    }
}

/// Identifies the mesh buffer backing an [`EvaluatedPartInstance`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvaluatedMeshSource {
    /// Static `BBNDPK02` mesh loaded once into [`LoadedAssetPack::meshes_by_id`].
    PackedMesh(u32),
    /// Runtime-generated procedural mesh slice inside [`EvaluatedSceneOutput::procedural_meshes`].
    ProceduralMesh(usize),
}

/// One placed mesh entity produced by [`CompiledNodeAsset::evaluate_dynamic`].
#[derive(Debug, Clone)]
pub struct EvaluatedPartInstance {
    /// Source part or slice name.
    pub name: String,
    /// Mesh handle source (`PackedMesh` or `ProceduralMesh`).
    pub mesh_source: EvaluatedMeshSource,
    /// Index into the asset's material table.
    pub material_index: u32,
    /// Local Bevy Y-up transform relative to the procedural asset's root entity.
    pub transform: Transform,
    /// Computed visibility (`Inherited` or `Hidden`).
    pub visibility: Visibility,
    /// Evaluated shape-key morph target weights `morph_0..morph_3`.
    pub morph_weights: [f32; 4],
    /// Propagated `INSTANCE`-domain attributes from `InstanceOnPoints`.
    pub instance_attributes: BTreeMap<String, AttrValue>,
}

/// Complete scene output returned by [`CompiledNodeAsset::evaluate_dynamic`].
#[derive(Debug, Clone, Default)]
pub struct EvaluatedSceneOutput {
    /// Deduplicated runtime-triangulated procedural mesh slices.
    pub procedural_meshes: Vec<TriangulatedMeshPart>,
    /// Placed mesh instances (both collection parts and procedural mesh slices).
    pub placed_parts: Vec<EvaluatedPartInstance>,
    /// Raw evaluated [`GeoData`] (point cloud, splines, instances, and named attributes), shared
    /// with the creation cache when no dynamic instruction changes it.
    pub output_geo: Arc<GeoData>,
}

/// Resource storing once-uploaded `BBNDPK02` [`Mesh`] handles, base [`StandardMaterial`]s, and
/// auxiliary 2D [`Image`] handles for asset type `A`.
#[derive(Resource)]
pub struct LoadedAssetPack<A: CompiledNodeAsset> {
    /// Deduplicated static meshes keyed by `mesh_id`, storing `(Handle<Mesh>, triangle_count)`.
    pub meshes_by_id: BTreeMap<u32, (Handle<Mesh>, usize)>,
    /// Base `StandardMaterial` configurations per material slot.
    pub base_materials: Vec<StandardMaterial>,
    /// Auxiliary 2D texture handles per material slot keyed by [`EmbeddedTextureSlot::key`].
    pub extra_textures: Vec<BTreeMap<String, Handle<Image>>>,
    /// Total triangles across all unique static packed meshes.
    pub unique_packed_triangles: usize,
    /// Total vertices across all unique static packed meshes.
    pub unique_packed_vertices: usize,
    /// Total disk bytes read from `.pack` and `.png` files.
    pub pack_bytes: u64,
    pub(crate) occlusion: Option<OcclusionData>,
    _marker: PhantomData<A>,
}

/// Loads all `BBNDPK02` mesh packs, standard PBR textures, compile-time baked textures, and
/// auxiliary material textures for asset `A` into `world`.
///
/// # Errors
///
/// Returns an error if a referenced mesh pack or image cannot be read or decoded.
pub fn load_asset_pack_into_world<A: CompiledNodeAsset>(
    world: &mut World,
    pack_dir: Option<&Path>,
) -> anyhow::Result<LoadedAssetPack<A>> {
    let ctx = A::static_context();
    let mut meshes_by_id = BTreeMap::new();
    let mut unique_tris = 0usize;
    let mut unique_verts = 0usize;
    let mut pack_bytes = 0u64;
    let has_meshes = world.contains_resource::<bevy::asset::Assets<Mesh>>();
    let mut occlusion = if has_meshes {
        OcclusionData::new(A::DIRECTIONAL_OCCLUSION, A::EXTRA_VERTEX_ATTRIBUTES)?
    } else {
        None
    };

    let pack_files: BTreeSet<_> = ctx
        .collections
        .values()
        .filter_map(|col| col.binary_pack_file.as_deref())
        .collect();
    for bin_file in pack_files {
        let bytes = sidecar_bytes::<A>(pack_dir, bin_file)?;
        pack_bytes += bytes.len() as u64;
        for pm in decode_mesh_pack(&bytes).with_context(|| format!("decoding {bin_file}"))? {
            if meshes_by_id.contains_key(&pm.mesh_id) {
                continue;
            }
            let tris = pm.triangle_count();
            unique_tris += tris;
            unique_verts += pm.vertex_count();
            let handle = if has_meshes {
                let mut mesh = packed_mesh_to_bevy_mesh(&pm, A::EXTRA_VERTEX_ATTRIBUTES);
                if let Some(data) = &mut occlusion {
                    data.prepare(pm.mesh_id, &mut mesh);
                }
                world.resource_mut::<bevy::asset::Assets<Mesh>>().add(mesh)
            } else {
                Handle::default()
            };
            meshes_by_id.insert(pm.mesh_id, (handle, tris));
        }
    }

    let has_images = world.contains_resource::<bevy::asset::Assets<Image>>();
    let mut base_materials = Vec::with_capacity(ctx.materials_meta.len().max(1));
    let mut extra_textures = Vec::with_capacity(ctx.materials_meta.len().max(1));

    for mmeta in &ctx.materials_meta {
        let (std_mat, extra_map) =
            build_standard_material_slot::<A>(world, mmeta, pack_dir, has_images, &mut pack_bytes)?;
        base_materials.push(std_mat);
        extra_textures.push(extra_map);
    }

    if base_materials.is_empty() {
        base_materials.push(StandardMaterial {
            opaque_render_method: OpaqueRendererMethod::Forward,
            ..Default::default()
        });
        extra_textures.push(BTreeMap::new());
    }

    Ok(LoadedAssetPack {
        meshes_by_id,
        base_materials,
        extra_textures,
        unique_packed_triangles: unique_tris,
        unique_packed_vertices: unique_verts,
        pack_bytes,
        occlusion,
        _marker: PhantomData,
    })
}

fn build_standard_material_slot<A: CompiledNodeAsset>(
    world: &mut World,
    mmeta: &EmbeddedMaterialMeta,
    pack_dir: Option<&Path>,
    has_images: bool,
    pack_bytes: &mut u64,
) -> anyhow::Result<(StandardMaterial, BTreeMap<String, Handle<Image>>)> {
    let alpha_mode = match mmeta.alpha_mode {
        AlphaModeIr::Opaque => AlphaMode::Opaque,
        AlphaModeIr::Mask { cutoff } => AlphaMode::Mask(cutoff),
        AlphaModeIr::Blend => AlphaMode::Blend,
    };
    let [r, g, b, a] = mmeta.base_color_factor;
    let mut std_mat = StandardMaterial {
        base_color: Color::linear_rgba(r, g, b, a),
        perceptual_roughness: if mmeta.orm_texture.is_some() {
            1.0
        } else {
            mmeta.roughness_factor
        },
        metallic: if mmeta.orm_texture.is_some() {
            1.0
        } else {
            mmeta.metallic_factor
        },
        double_sided: mmeta.double_sided,
        clearcoat: mmeta.clearcoat_factor,
        specular_transmission: mmeta.specular_transmission_factor,
        diffuse_transmission: mmeta.diffuse_transmission_factor,
        anisotropy_strength: mmeta.anisotropy_factor,
        cull_mode: if mmeta.double_sided {
            None
        } else {
            Some(bevy::render::render_resource::Face::Back)
        },
        alpha_mode,
        opaque_render_method: OpaqueRendererMethod::Forward,
        ..Default::default()
    };

    let mut extra_map = BTreeMap::new();
    if has_images {
        let mut load =
            |slot: &EmbeddedTextureSlot| load_texture_slot::<A>(world, pack_dir, slot, pack_bytes);
        std_mat.base_color_texture = mmeta
            .base_color_texture
            .as_ref()
            .map(&mut load)
            .transpose()?;
        std_mat.metallic_roughness_texture =
            mmeta.orm_texture.as_ref().map(&mut load).transpose()?;
        std_mat.occlusion_texture = std_mat.metallic_roughness_texture.clone();
        std_mat.normal_map_texture = mmeta
            .normal_map_texture
            .as_ref()
            .map(&mut load)
            .transpose()?;
        std_mat.emissive_texture = mmeta.emissive_texture.as_ref().map(&mut load).transpose()?;
        for slot in &mmeta.extra_textures {
            extra_map.insert(slot.key.clone(), load(slot)?);
        }
    }
    Ok((std_mat, extra_map))
}

fn sidecar_bytes<A: CompiledNodeAsset>(
    pack_dir: Option<&Path>,
    path: &str,
) -> anyhow::Result<Cow<'static, [u8]>> {
    if let Some(dir) = pack_dir {
        let path = dir.join(path);
        fs::read(&path)
            .map(Cow::Owned)
            .with_context(|| format!("reading {}", path.display()))
    } else {
        A::embedded_file(path)
            .map(Cow::Borrowed)
            .with_context(|| format!("missing embedded asset {path}"))
    }
}

fn load_texture_slot<A: CompiledNodeAsset>(
    world: &mut World,
    pack_dir: Option<&Path>,
    slot: &EmbeddedTextureSlot,
    pack_bytes: &mut u64,
) -> anyhow::Result<Handle<Image>> {
    let img = if let Some(baked) = &slot.embedded_baked {
        build_bevy_image(
            baked.width,
            baked.height,
            baked.rgba8.clone(),
            slot.is_srgb,
            slot.wrap,
        )
    } else {
        let bytes = sidecar_bytes::<A>(pack_dir, &slot.relative_path)?;
        *pack_bytes += bytes.len() as u64;
        let rgba = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
            .with_context(|| format!("decoding {}", slot.relative_path))?
            .to_rgba8();
        let (w, h) = rgba.dimensions();
        build_bevy_image(w, h, rgba.into_raw(), slot.is_srgb, slot.wrap)
    };
    Ok(world.resource_mut::<bevy::asset::Assets<Image>>().add(img))
}

fn build_bevy_image(
    width: u32,
    height: u32,
    rgba8: Vec<u8>,
    is_srgb: bool,
    wrap: WrapMode,
) -> Image {
    let format = if is_srgb {
        TextureFormat::Rgba8UnormSrgb
    } else {
        TextureFormat::Rgba8Unorm
    };
    let mut img = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba8,
        format,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    let addr = match wrap {
        WrapMode::Periodic => ImageAddressMode::Repeat,
        WrapMode::Clamp => ImageAddressMode::ClampToEdge,
        WrapMode::Mirror => ImageAddressMode::MirrorRepeat,
    };
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: addr,
        address_mode_v: addr,
        ..ImageSamplerDescriptor::linear()
    });
    img
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_blender_nodes_core::{blender_pos_to_bevy, mesh_line};

    #[test]
    fn separated_children_apply_local_edits_about_their_own_pivots() -> anyhow::Result<()> {
        let ctx = StaticAssetContext::from_embedded_json(
            r#"{"collections":{"Kit":{"collection_name":"Kit","entries":[
                {"index":0,"name":"A","pivot":"Object","parts":[
                    {"name":"A","local_translation":[4,2,0],"material_index":0,"mesh_id":1}]},
                {"index":1,"name":"B","pivot":{"Collection":[1,1,0]},"parts":[
                    {"name":"B1","local_translation":[4,2,0],"material_index":0,"mesh_id":1},
                    {"name":"B2","local_translation":[1,1,0],"material_index":0,"mesh_id":1}]},
                {"index":2,"name":"Legacy","parts":[
                    {"name":"C","local_translation":[4,2,0],"material_index":0,"mesh_id":1}]}
            ]}}}"#,
        )?;
        // In the child's frame the ordered edits send (x, y) to (-3y, 2x + 2).
        for (separate, expected) in [
            (true, [(4., 4.), (-2., 9.), (1., 3.), (-6., 10.)]),
            (false, [(-6., 10.), (-6., 10.), (-3., 4.), (-6., 10.)]),
        ] {
            let kit = ctx
                .collection_instances("Kit", separate)
                .rotate_instances(|_| true, |_| Vec3::Z * std::f32::consts::FRAC_PI_2, true)
                .scale_instances(|_| true, |_| Vec3::new(2., 3., 1.))
                .translate_instances(|_| true, |_| Vec3::X, true);
            let scene = ctx.assemble_scene_output(kit, &|_| 0., &[]);
            assert_eq!(scene.placed_parts.len(), expected.len());
            for (part, (x, y)) in scene.placed_parts.iter().zip(expected) {
                let position = blender_pos_to_bevy(Vec3::new(x, y, 0.));
                assert!(
                    part.transform.translation.distance(position) < 1e-5,
                    "{}",
                    part.name
                );
            }
        }
        Ok(())
    }

    #[test]
    fn inline_and_direct_geometry_use_the_same_material_requirements() {
        let context = StaticAssetContext::default();
        let tile = bevy_blender_nodes_core::mesh_grid(1., 1., 2, 2);
        let instances = mesh_line(2, Vec3::ZERO, Vec3::X).instance_on_points(
            Some(&tile),
            |_, _| true,
            false,
            |_, _| 0,
            |_, _| Vec3::ZERO,
            |_, _| Vec3::ONE,
        );
        let mut scene = tile;
        scene.instances = instances.instances;
        let eager = context.assemble_scene_output(scene.clone(), &|_| 0., &[]);
        let masked = context.assemble_scene_output_with_tangent_mask(scene, &|_| 0., &[], &[false]);
        for output in [&eager, &masked] {
            assert_eq!(output.placed_parts.len(), 3);
            assert_eq!(output.procedural_meshes.len(), 2);
        }
        for (full, part) in eager
            .procedural_meshes
            .iter()
            .zip(&masked.procedural_meshes)
        {
            assert_eq!(full.positions, part.positions);
            assert_eq!(full.indices, part.indices);
            assert_eq!(full.tangents.len(), 4);
            assert_eq!(part.tangents.len(), 0);
        }
    }

    #[test]
    fn collection_children_can_be_grouped_or_picked_with_wrapped_indices() -> anyhow::Result<()> {
        let ctx = StaticAssetContext::from_embedded_json(
            r#"{
            "collections": {"Library": {"collection_name":"Library","binary_pack_file":null,"entries":[
                {"index":0,"name":"A","parts":[{"name":"first","local_translation":[0,0,0],"material_index":0,"mesh_id":8}]},
                {"index":1,"name":"B","parts":[{"name":"second","local_translation":[0,0,0],"material_index":0,"mesh_id":9}]}
            ]}}
        }"#,
        )?;
        let points = mesh_line(2, Vec3::ZERO, Vec3::X);
        let instances = |separate, pick| {
            let library = ctx.collection_instances("Library", separate);
            assert_eq!(library.instances.len(), if separate { 2 } else { 1 });
            points.instance_on_points(
                Some(&library),
                |_, _| true,
                pick,
                |_, i| i as i32 - 1,
                |_, _| Vec3::ZERO,
                |_, _| Vec3::ONE,
            )
        };
        for separate in [false, true] {
            let scene = ctx.assemble_scene_output(instances(separate, false), &|_| 0., &[]);
            assert_eq!(
                scene
                    .placed_parts
                    .iter()
                    .map(|p| p.mesh_source)
                    .collect::<Vec<_>>(),
                [8, 9, 8, 9].map(EvaluatedMeshSource::PackedMesh)
            );
            assert_eq!(scene.placed_parts[3].transform.translation, Vec3::X);
        }
        let scene = ctx.assemble_scene_output(instances(true, true), &|_| 0., &[]);
        assert_eq!(
            scene
                .placed_parts
                .iter()
                .map(|p| p.mesh_source)
                .collect::<Vec<_>>(),
            [9, 8].map(EvaluatedMeshSource::PackedMesh)
        );
        Ok(())
    }
}
