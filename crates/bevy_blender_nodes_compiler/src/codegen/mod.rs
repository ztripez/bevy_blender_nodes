//! Multi-backend Bevy `0.20.1` plugin crate generator orchestrating:
//! - [`material_ext`]: `<Asset>ShaderUniforms` + `<Asset>MaterialExt` + custom `@location(8..)` layout
//! - [`wesl_vertex`]: WESL vertex shader (`shaders/vertex.wesl`)
//! - [`wesl_fragment`]: OpenPBR `1.1.2` WESL fragment shader (`shaders/fragment.wesl`)
//! - `regions`: one Bevy component and kernel for each group of nodes with the same inputs
//! - [`rust_ssa`]: the Rust code of the nodes in a kernel

mod closure_erasure;
mod field_sharing;
mod last_use;
pub mod material_ext;
mod menu_items;
pub use menu_items::menu_items;
mod regions;
pub mod rust_ssa;
pub mod wesl_fragment;
pub mod wesl_vertex;

use crate::{
    analysis::{CompiledAssetBundle, CompiledMaterialEntry, ResolvedTexSlot},
    codegen::{
        material_ext::{emit_build_material_ext_body, emit_rust_material_ext_defs, fnv1a_u32},
        regions::emit_regions,
        wesl_fragment::emit_fragment_wesl,
        wesl_vertex::emit_vertex_wesl,
    },
};
use bevy_blender_nodes_core::CODEGEN_VERSION;
use bevy_blender_nodes_ir::{AlphaModeIr, ExecStage, SocketValue, ValueType};
use image::{ImageBuffer, Rgba};
use openpbr_core::{Input, WrapMode};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    fs,
    io::Cursor,
    path::Path,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Complete set of generated files comprising a standalone Bevy `0.20.1` procedural asset plugin crate.
#[derive(Debug, Clone)]
pub struct GeneratedCrateFiles {
    /// Cargo package name.
    pub crate_name: String,
    /// Generated `Cargo.toml` manifest.
    pub cargo_toml: String,
    /// Formatted `src/lib.rs` source code.
    pub lib_rs: String,
    /// Generated Bevy `0.20.1` WESL vertex shader (`src/shaders/vertex.wesl`).
    pub vertex_wesl: String,
    /// Generated Bevy `0.20.1` OpenPBR WESL fragment shader (`src/shaders/fragment.wesl`).
    pub fragment_wesl: String,
    /// Embedded static payload JSON (`src/static_asset.json`).
    pub static_asset_json: String,
    /// Compile-time baked PNG files `(relative_path, png_bytes)`.
    pub baked_png_files: Vec<(String, Vec<u8>)>,
    /// Original texture and mesh-pack bytes in the order used by generated `include_bytes!` calls.
    pub source_files: Vec<Vec<u8>>,
}

impl GeneratedCrateFiles {
    /// Writes the generated Bevy `0.20.1` plugin crate (and any compile-time baked PNG textures)
    /// into `out_dir`.
    ///
    /// # Errors
    ///
    /// Returns an error if creating directories or writing files under `out_dir` fails.
    pub fn write_to_dir(&self, out_dir: &Path) -> anyhow::Result<()> {
        fs::create_dir_all(out_dir.join("src/shaders"))?;
        fs::write(out_dir.join("Cargo.toml"), &self.cargo_toml)?;
        fs::write(out_dir.join("src/lib.rs"), &self.lib_rs)?;
        fs::write(out_dir.join("src/shaders/vertex.wesl"), &self.vertex_wesl)?;
        fs::write(
            out_dir.join("src/shaders/fragment.wesl"),
            &self.fragment_wesl,
        )?;
        fs::write(
            out_dir.join("src/static_asset.json"),
            &self.static_asset_json,
        )?;
        if !self.source_files.is_empty() {
            fs::create_dir_all(out_dir.join("src/pack"))?;
            for (index, bytes) in self.source_files.iter().enumerate() {
                fs::write(out_dir.join(format!("src/pack/{index}")), bytes)?;
            }
        }
        for (rel, png_bytes) in &self.baked_png_files {
            let dst = out_dir.join(rel);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(dst, png_bytes)?;
        }
        Ok(())
    }
}

/// Generates a complete, self-contained Bevy `0.20.1` plugin crate from an analyzed [`CompiledAssetBundle`].
///
/// # Errors
///
/// Returns an error if `bundle.report.has_errors()` is `true`, if static payload JSON serialization
/// fails, or if the emitted Rust source fails `syn` AST validation.
pub fn generate_bevy_plugin_crate(
    bundle: &CompiledAssetBundle,
    crate_name: &str,
    workspace_root: &Path,
) -> anyhow::Result<GeneratedCrateFiles> {
    generate_plugin(bundle, crate_name, Some(workspace_root), None)
}

/// Generates a plugin using a registry runtime by default, or a development workspace override.
/// Supplying the directory of the source IR embeds all referenced textures and mesh packs.
///
/// # Errors
///
/// Returns an error for invalid source graphs, package names, missing sidecars, or code generation failures.
pub fn generate_plugin(
    bundle: &CompiledAssetBundle,
    crate_name: &str,
    workspace_root: Option<&Path>,
    source_dir: Option<&Path>,
) -> anyhow::Result<GeneratedCrateFiles> {
    anyhow::ensure!(
        !crate_name.is_empty()
            && crate_name.len() <= 64
            && crate_name.starts_with(|c: char| c.is_ascii_alphabetic())
            && crate_name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
            && syn::parse_str::<syn::Ident>(&crate_name.replace('-', "_")).is_ok(),
        "invalid Cargo package name {crate_name:?}"
    );
    if bundle.report.has_errors() {
        let msgs: Vec<String> = bundle
            .report
            .diagnostics
            .iter()
            .filter(|d| d.severity == bevy_blender_nodes_ir::DiagnosticSeverity::Error)
            .map(|d| format!("[{}:{}] {}", d.tree, d.node, d.message))
            .collect();
        anyhow::bail!(
            "cannot generate Bevy plugin for `{}` due to {} compiler error(s):\n{}",
            bundle.project.asset_name,
            msgs.len(),
            msgs.join("\n")
        );
    }

    let pascal = to_pascal_case(&bundle.project.asset_name);
    let runtime = workspace_root.map_or_else(
        || Ok(format!("\"{VERSION}\"")),
        |root| {
            let path = root.join("crates/bevy_blender_nodes").canonicalize()?;
            anyhow::ensure!(
                path.join("Cargo.toml").is_file(),
                "missing runtime manifest in {}",
                path.display()
            );
            Ok::<_, anyhow::Error>(format!(
                "{{ version = \"{VERSION}\", path = {} }}",
                serde_json::to_string(&path)?
            ))
        },
    )?;

    let cargo_toml = format!(
        r#"[package]
name = "{crate_name}"
version = "{VERSION}"
edition = "2024"
rust-version = "1.97.1"

[dependencies]
bevy = {{ version = "0.20.1", default-features = false, features = [
    "std",
    "bevy_asset",
    "bevy_camera",
    "bevy_color",
    "bevy_image",
    "bevy_material",
    "bevy_mesh",
    "bevy_pbr",
    "bevy_render",
    "bevy_shader",
    "png",
] }}
bevy_blender_nodes = {runtime}
bevy_math = {{ version = "0.20.1", features = ["serialize"] }}
"#
    );

    let vertex_wesl = emit_vertex_wesl(bundle, &pascal);
    let fragment_wesl = emit_fragment_wesl(bundle, &pascal);

    let (static_payload, baked_png_files) = build_static_payload_and_pngs(bundle)?;
    let static_asset_json = serde_json::to_string(&static_payload)?;

    let (source_files, embedded_file) = embedded_sidecars(bundle, source_dir)?;
    let raw_rs = emit_plugin_lib_rs(
        bundle,
        &pascal,
        &embedded_file,
        [
            fnv1a_u32(crate_name),
            fnv1a_u32(&vertex_wesl),
            fnv1a_u32(&fragment_wesl),
        ],
    );
    let mut syntax = syn::parse_file(&raw_rs)?;
    field_sharing::share_fields(&mut syntax);
    closure_erasure::erase_deep_closures(&mut syntax);
    last_use::move_last_uses(&mut syntax);
    let lib_rs = prettyplease::unparse(&syntax);

    Ok(GeneratedCrateFiles {
        crate_name: crate_name.to_string(),
        cargo_toml,
        lib_rs,
        vertex_wesl,
        fragment_wesl,
        static_asset_json,
        baked_png_files,
        source_files,
    })
}

/// Reads sidecars before writing output so re-exporting a bundle in place is safe.
fn embedded_sidecars(
    bundle: &CompiledAssetBundle,
    source_dir: Option<&Path>,
) -> anyhow::Result<(Vec<Vec<u8>>, String)> {
    use anyhow::Context;
    let Some(source_dir) = source_dir else {
        return Ok((Vec::new(), String::new()));
    };
    let root = source_dir.canonicalize()?;
    let mut names = BTreeSet::new();
    for collection in bundle.project.collections.values() {
        if let Some(path) = &collection.binary_pack_file {
            names.insert(path);
        } else {
            anyhow::ensure!(
                collection.entries.iter().all(|e| e.parts.is_empty()),
                "collection {:?} is missing its prototype mesh pack; export the bundle with sidecars",
                collection.collection_name
            );
        }
    }
    for material in &bundle.materials {
        let slots = &material.tex_bindings;
        for slot in slots
            .std_base_color
            .iter()
            .chain(&slots.std_normal_map)
            .chain(&slots.std_orm)
            .chain(&slots.extra_slots)
        {
            if slot.baked.is_none() {
                names.insert(&slot.relative_path);
            }
        }
    }
    let mut files = Vec::new();
    let mut arms = String::new();
    for name in names {
        anyhow::ensure!(
            !name.is_empty()
                && Path::new(name)
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_))),
            "invalid relative asset path {name:?}"
        );
        let path = root
            .join(name)
            .canonicalize()
            .with_context(|| format!("locating referenced asset {name:?}"))?;
        anyhow::ensure!(
            path.starts_with(&root),
            "asset {name:?} is outside the export directory"
        );
        let index = files.len();
        files.push(fs::read(&path).with_context(|| format!("reading referenced asset {name:?}"))?);
        writeln!(arms, "{name:?} => Some(include_bytes!(\"pack/{index}\")),")?;
    }
    let method = format!(
        "fn embedded_file(path: &str) -> Option<&'static [u8]> {{ match path {{ {arms} _ => None }} }}"
    );
    Ok((files, method))
}

#[derive(Serialize, Deserialize)]
struct SerializedBakedImg {
    width: u32,
    height: u32,
    rgba8: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
struct SerializedTexSlot {
    key: String,
    relative_path: String,
    is_srgb: bool,
    wrap: WrapMode,
    embedded_baked: Option<SerializedBakedImg>,
}

#[derive(Serialize, Deserialize)]
struct SerializedMatMeta {
    name: String,
    double_sided: bool,
    alpha_mode: AlphaModeIr,
    base_color_factor: [f32; 4],
    roughness_factor: f32,
    metallic_factor: f32,
    #[serde(default)]
    clearcoat_factor: f32,
    #[serde(default)]
    specular_transmission_factor: f32,
    #[serde(default)]
    diffuse_transmission_factor: f32,
    #[serde(default)]
    anisotropy_factor: f32,
    base_color_texture: Option<SerializedTexSlot>,
    orm_texture: Option<SerializedTexSlot>,
    normal_map_texture: Option<SerializedTexSlot>,
    emissive_texture: Option<SerializedTexSlot>,
    extra_textures: Vec<SerializedTexSlot>,
}

#[derive(Serialize, Deserialize)]
struct SerializedStaticPayload {
    referenced_curves: BTreeMap<String, bevy_blender_nodes_ir::CurveObjectIr>,
    referenced_meshes: BTreeMap<String, bevy_blender_nodes_ir::MeshIr>,
    input_mesh: Option<bevy_blender_nodes_ir::MeshIr>,
    collections: BTreeMap<String, bevy_blender_nodes_ir::PrototypeCollectionIr>,
    materials_meta: Vec<SerializedMatMeta>,
    root_drivers: Vec<bevy_blender_nodes_ir::ObjectTransformDriverIr>,
    geo_images: BTreeMap<String, bevy_blender_nodes_ir::GeoImageIr>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    fonts: BTreeMap<String, bevy_blender_nodes_ir::FontIr>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    volume_files: BTreeMap<String, Vec<bevy_blender_nodes_ir::GridIr>>,
}

fn serialize_resolved_slot(slot: &ResolvedTexSlot) -> SerializedTexSlot {
    SerializedTexSlot {
        key: slot.key.clone(),
        relative_path: slot.relative_path.clone(),
        is_srgb: slot.is_srgb,
        wrap: slot.wrap,
        embedded_baked: slot.baked.as_ref().map(|b| SerializedBakedImg {
            width: b.width,
            height: b.height,
            rgba8: b.rgba8.clone(),
        }),
    }
}

type BakedPngList = Vec<(String, Vec<u8>)>;

#[derive(Default)]
struct FormattedParamStructs {
    creation_fields: String,
    creation_defaults: String,
    dynamic_fields: String,
    dynamic_defaults: String,
    lookup_arms: String,
    /// Associated constants of Menu fields on the creation struct.
    creation_consts: String,
    /// Associated constants of Menu fields on the dynamic struct.
    dynamic_consts: String,
}

fn lobe_factor(weight: &Input<f32>) -> f32 {
    match weight {
        Input::Constant(weight) => weight.clamp(0.0, 1.0),
        _ => 1.0,
    }
}

fn build_static_payload_and_pngs(
    bundle: &CompiledAssetBundle,
) -> anyhow::Result<(SerializedStaticPayload, BakedPngList)> {
    let mut baked_pngs = Vec::new();
    let mut materials_meta = Vec::with_capacity(bundle.materials.len());

    for mat in &bundle.materials {
        for bt in &mat.baked_textures {
            let img_buf: ImageBuffer<Rgba<u8>, Vec<u8>> =
                ImageBuffer::from_raw(bt.image.width, bt.image.height, bt.image.rgba8.clone())
                    .ok_or_else(|| anyhow::anyhow!("invalid baked RGBA8 dimensions"))?;
            let mut png_bytes = Vec::new();
            img_buf.write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)?;
            baked_pngs.push((bt.relative_path.clone(), png_bytes));
        }

        let base_rgb = match mat.surface.base_color {
            Input::Constant(c) => c,
            _ => [1.0, 1.0, 1.0],
        };
        let opacity = match mat.surface.geometry_opacity {
            Input::Constant(a) => a,
            _ => 1.0,
        };
        let roughness = match mat.surface.specular_roughness {
            Input::Constant(r) => r,
            _ => 0.5,
        };
        let metalness = match mat.surface.base_metalness {
            Input::Constant(m) => m,
            _ => 0.0,
        };

        materials_meta.push(SerializedMatMeta {
            name: mat.name.clone(),
            double_sided: mat.double_sided,
            alpha_mode: mat.alpha_mode,
            base_color_factor: [base_rgb[0], base_rgb[1], base_rgb[2], opacity],
            roughness_factor: roughness,
            metallic_factor: metalness,
            // A nonzero value specializes Bevy's lighting for the authored dynamic lobe.
            // The generated fragment supplies the actual surface weight for each pixel.
            clearcoat_factor: lobe_factor(&mat.surface.coat_weight),
            specular_transmission_factor: lobe_factor(&mat.surface.transmission_weight),
            diffuse_transmission_factor: if matches!(
                mat.surface.geometry_thin_walled,
                Input::Constant(false)
            ) {
                0.0
            } else {
                lobe_factor(&mat.surface.subsurface_weight)
            },
            anisotropy_factor: lobe_factor(&mat.surface.specular_roughness_anisotropy),
            base_color_texture: mat
                .tex_bindings
                .std_base_color
                .as_ref()
                .map(serialize_resolved_slot),
            orm_texture: mat
                .tex_bindings
                .std_orm
                .as_ref()
                .map(serialize_resolved_slot),
            normal_map_texture: mat
                .tex_bindings
                .std_normal_map
                .as_ref()
                .map(serialize_resolved_slot),
            emissive_texture: None,
            extra_textures: mat
                .tex_bindings
                .extra_slots
                .iter()
                .map(serialize_resolved_slot)
                .collect(),
        });
    }

    let payload = SerializedStaticPayload {
        referenced_curves: bundle.project.referenced_curves.clone(),
        referenced_meshes: bundle.project.referenced_meshes.clone(),
        input_mesh: bundle.project.input_mesh.clone(),
        collections: bundle.project.collections.clone(),
        materials_meta,
        root_drivers: bundle.project.root_drivers.clone(),
        geo_images: bundle.project.geo_images.clone(),
        fonts: bundle.project.fonts.clone(),
        volume_files: bundle.project.volume_files.clone(),
    };
    Ok((payload, baked_pngs))
}

/// Generated field type and default literal of an exposed input, or `None` for no field.
fn param_field(input: &bevy_blender_nodes_ir::AssetInputIr) -> Option<(&'static str, String)> {
    Some(match input.value_type {
        // Collection datablocks have already been bound in the generated graph, and String
        // nodes fold to constants, so a String input keeps its exported value.
        ValueType::Collection | ValueType::Object | ValueType::String => return None,
        // Rotations are XYZ Euler angles in radians, as Blender shows them.
        ValueType::Vec3 | ValueType::Rotation => {
            let [x, y, z] = input.default_value.as_vec3();
            ("Vec3", format!("Vec3::new({x:?}, {y:?}, {z:?})"))
        }
        ValueType::Color => {
            let [r, g, b, a] = match input.default_value {
                SocketValue::Vec4(rgba) => rgba,
                ref other => {
                    let [r, g, b] = other.as_vec3();
                    [r, g, b, 1.0]
                }
            };
            ("Vec4", format!("Vec4::new({r:?}, {g:?}, {b:?}, {a:?})"))
        }
        ValueType::Matrix => {
            let cols = match input.default_value {
                SocketValue::Mat4(m) => m,
                _ => bevy_math::Mat4::IDENTITY.to_cols_array(),
            };
            ("Mat4", format!("Mat4::from_cols_array(&{cols:?})"))
        }
        ValueType::Menu => {
            let tag =
                bevy_blender_nodes_core::menu_tag(input.default_value.as_str().unwrap_or_default());
            ("i32", format!("{tag}_i32"))
        }
        ValueType::Int => ("i32", format!("{}_i32", input.default_value.as_i32())),
        ValueType::Bool => ("bool", format!("{}", input.default_value.as_bool())),
        _ => ("f32", format!("{:?}_f32", input.default_value.as_f32())),
    })
}

/// Scalar read of field `owner.ident` for `lookup_param`, or `None` when it has no scalar.
fn param_lookup(value_type: ValueType, owner: &str, ident: &str) -> Option<String> {
    Some(match value_type {
        ValueType::Bool => format!("if {owner}.{ident} {{ 1.0_f32 }} else {{ 0.0_f32 }}"),
        ValueType::Int | ValueType::Menu => format!("{owner}.{ident} as f32"),
        ValueType::Vec3 | ValueType::Color | ValueType::Rotation => format!("{owner}.{ident}.x"),
        ValueType::Matrix => return None,
        _ => format!("{owner}.{ident}"),
    })
}

fn format_param_structs(bundle: &CompiledAssetBundle) -> FormattedParamStructs {
    let mut out = FormattedParamStructs::default();
    let mut used_consts = BTreeSet::new();
    for cls in &bundle.report.inputs {
        let input = &cls.input;
        let ident = &input.rust_ident;
        let name = &input.name;
        let Some((ty_str, def_lit)) = param_field(input) else {
            continue;
        };
        let mut doc = if input.description.is_empty() {
            format!("Blender input `{name}`.")
        } else {
            input.description.clone()
        };
        let creation = cls.primary_stage == ExecStage::CpuCreation;
        if input.value_type == ValueType::Menu
            && let bevy_blender_nodes_ir::InputSourceIr::ModifierSocket { identifier } =
                &input.source
        {
            let consts = menu_items::menu_constants(
                &bundle.project,
                identifier,
                ident,
                name,
                &mut used_consts,
            );
            doc.push_str(
                " A menu item tag: one of the associated constants, or \
                 `bevy_blender_nodes::core::menu_tag(item_name)`.",
            );
            if creation {
                out.creation_consts.push_str(&consts);
            } else {
                out.dynamic_consts.push_str(&consts);
            }
        }
        let (fields, defaults, owner) = if creation {
            (&mut out.creation_fields, &mut out.creation_defaults, "self")
        } else {
            (
                &mut out.dynamic_fields,
                &mut out.dynamic_defaults,
                "dynamic",
            )
        };
        let _ = writeln!(fields, "    #[doc = {doc:?}]\n    pub {ident}: {ty_str},");
        let _ = writeln!(defaults, "            {ident}: {def_lit},");
        if let Some(read) = param_lookup(input.value_type, owner, ident) {
            let _ = writeln!(out.lookup_arms, "            {name:?} => {read},");
        }
    }
    out
}

const LIB_RS_PREAMBLE: &str = r#"#![allow(
    unused_variables,
    unused_parens,
    unused_imports,
    clippy::all,
    clippy::pedantic
)]

use bevy::{ecs::query::QueryItem, prelude::*};
use bevy_blender_nodes::{
    AssetInputs, AssetPackConfig, CompiledNodeAsset, CompiledNodePlugin, EvaluatedSceneOutput,
    ExtraVertexAttrSpec, GraphRegion, RegionBundle, RegionRun, StaticAssetContext,
    VertexAttrSource, add_region,
    core::{
        AccumulateMode, AlignAxis, AlignPivot, AttrColumn, AttrValue, AttributeFilterSpec, BlenderMathOp,
        BlenderVecMathOp, BooleanMathOp, CircleFillType, ColumnMemo, CompareOp, CoordSpace, DeleteMode,
        EvaluatedCurve, FieldCtx, FieldMemo, FieldStatOp, GeoData, IntegerMathOp, MergeDistanceMode, PointTable,
        ProximityTarget, RaycastInterp, RenameAttrMode, TransferDomainIds, TransferPatternMode,
        UvPackMethod, UvTangentMethod, UvUnwrapMethod, VectorRotateMode, align_euler_to_vector,
        align_rotation_to_vector, axes_to_rotation, blackbody_temperature_to_rgb, combine_matrix,
        combine_transform, convex_hull, curve_to_mesh, curve_to_points, DistributeMode,
        DistributeOptions, distribute_points_on_faces,
        euler_xyz_to_quat, eval_blender_math, eval_blender_vec_math, eval_boolean_math,
        eval_compare_f32, eval_integer_math, extrude_faces, flip_faces, hash_value_color,
        hash_value_float, hash_value_int, hash_value_mat4, hash_value_quat, hash_value_string,
        hash_value_vec3, invert_matrix,
        math_ops::{VectorCompareMode, eval_compare_i32, eval_compare_vector},
        matrix_determinant, matrix_multiply, matrix_svd, merge_by_distance, mesh_circle,
        mesh_cone, mesh_cube, mesh_cylinder, mesh_grid, mesh_ico_sphere, mesh_line,
        mesh_uv_sphere, polygon_normal, project_point,
        quat_to_euler_xyz, quaternion_to_rotation, radial_tiling, random_value_bool,
        random_value_float, random_value_int, random_value_vec3, rotate_euler, rotate_rotation,
        rotation_to_axis_angle, rotation_to_quaternion_elem, scale_elements_faces,
        separate_matrix_element, separate_transform, set_material_index, set_mesh_normal_free,
        set_mesh_normal_sharpness, set_mesh_normal_tangent_space, set_shade_smooth,
        subdivide_mesh, transform_direction, transform_point, transpose_matrix, vector_rotate,
        volume::{self, DynType, DynamicVal, GeoBundle, GeoList, GridClass, GridValueType, VolumeGrid},
    },
    ir::{AttrDomainIr, AttributeFormatIr},
    openpbr::{
        expr::{ColorRampStop, MapRangeInterp, RampInterp},
        math::{eval_color_ramp, eval_float_curve, eval_map_range},
        textures,
    },
};
use bevy_math::{Mat4, Quat, Vec2, Vec3, Vec4};
use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock},
};

const STATIC_ASSET_JSON: &str = include_str!("static_asset.json");
const VERTEX_WESL_SOURCE: &str = include_str!("shaders/vertex.wesl");
const FRAGMENT_WESL_SOURCE: &str = include_str!("shaders/fragment.wesl");

static STATIC_CTX: OnceLock<Arc<StaticAssetContext>> = OnceLock::new();

/// Shared Blender meshes, curves, materials and driver metadata for this plugin.
pub fn static_asset_context() -> &'static Arc<StaticAssetContext> {
    STATIC_CTX.get_or_init(|| {
        Arc::new(
            StaticAssetContext::from_embedded_json(STATIC_ASSET_JSON)
                .expect("invalid compiler-generated static asset payload"),
        )
    })
}"#;

fn dynamic_geometry_comparison(bundle: &CompiledAssetBundle) -> String {
    let mut geometry_changes: Vec<_> = bundle
        .report
        .inputs
        .iter()
        .filter(|input| input.affects_dynamic_geometry && !input.affects_cpu_creation)
        .map(|input| format!("previous.{0} != current.{0}", input.input.rust_ident))
        .collect();
    if geometry_changes.is_empty() {
        geometry_changes.push("false".into());
    }
    geometry_changes.join(" || ")
}

/// Whether the parameters that the material in a slot reads differ, as `match` arms by slot.
fn material_comparison(bundle: &CompiledAssetBundle) -> String {
    let comparison = |reads: &dyn Fn(&str) -> bool| {
        let changes: Vec<_> = bundle
            .report
            .inputs
            .iter()
            .filter(|input| reads(&input.input.name) && param_field(&input.input).is_some())
            .map(|input| {
                let (owner, field) = (rust_ssa::param_owner(input), &input.input.rust_ident);
                format!("old_{owner}.{field} != {owner}.{field}")
            })
            .collect();
        if changes.is_empty() {
            "false".into()
        } else {
            changes.join(" || ")
        }
    };
    let hoisted = bundle
        .hoisted_vertex_offset
        .map(|offset| bundle.geo_ssa.param_dependencies(offset))
        .unwrap_or_default();
    let mut arms = String::new();
    for (slot, material) in bundle.materials.iter().enumerate() {
        let changes = comparison(&|name| {
            hoisted.contains(name)
                || material.vertex_displacement_params.contains(name)
                || material.fragment_params.contains(name)
        });
        let _ = writeln!(arms, "            {slot} => {changes},");
    }
    let uniforms = &bundle.gpu_layout.uniform_params;
    let any = comparison(&|name| uniforms.iter().any(|(uniform, _)| uniform == name));
    let _ = writeln!(arms, "            _ => {any},");
    arms
}

// Emit a typed trait item only for assets that require this runtime feature.
// An older runtime would silently ignore an unknown field in the JSON payload.
fn emit_occlusion_queries(bundle: &CompiledAssetBundle) -> String {
    if !bundle.materials.iter().any(|m| m.directional_ao.is_some()) {
        return String::new();
    }
    let mut table = String::from(
        "const DIRECTIONAL_OCCLUSION: &'static [Option<bevy_blender_nodes::ir::DirectionalOcclusion>] = &[\n",
    );
    for mat in &bundle.materials {
        if let Some(q) = mat.directional_ao {
            let _ = writeln!(
                table,
                "Some(bevy_blender_nodes::ir::DirectionalOcclusion {{ direction: {:?}, distance: {:?}, samples: {} }}),",
                q.direction, q.distance, q.samples
            );
        } else {
            table.push_str("None,\n");
        }
    }
    table.push_str("];");
    table
}

/// The imports of a plugin, and the check that rejects it when it is compiled against a runtime that
/// generated code of this version does not match.
fn lib_rs_preamble() -> String {
    let message = "this plugin was generated for another version of bevy_blender_nodes: generate \
                   it again with the matching command-line tool or Blender extension";
    format!(
        "{LIB_RS_PREAMBLE}\n\n\
         const _: () = assert!(bevy_blender_nodes::CODEGEN_VERSION == {CODEGEN_VERSION}, {message:?});"
    )
}

fn shader_uuids([package, vertex, fragment]: [u32; 3]) -> [String; 2] {
    [
        format!("{package:08x}-0bb1-4020-9001-{vertex:08x}0001"),
        format!("{package:08x}-0bb1-4020-9002-{fragment:08x}0002"),
    ]
}

/// The methods that place the parts of an asset and tell which of its materials to update.
fn emit_scene_methods(bundle: &CompiledAssetBundle) -> String {
    let tangent_mask: Vec<_> = bundle
        .materials
        .iter()
        .map(CompiledMaterialEntry::requires_tangents)
        .collect();
    let material_changes = material_comparison(bundle);
    format!(
        r"    fn assemble_scene(
        AssetInputs {{ creation, dynamic, .. }}: &AssetInputs<Self>,
        output: Arc<GeoData>,
        ctx: &StaticAssetContext,
    ) -> EvaluatedSceneOutput {{
        let param_lookup = |name: &str| -> f32 {{ creation.lookup_param(dynamic, name) }};
        ctx.assemble_scene_output_with_tangent_mask(
            output,
            &param_lookup,
            Self::MORPH_TARGET_NAMES,
            &{tangent_mask:?},
        )
    }}

    fn material_changed(
        slot: u32,
        (old_creation, old_dynamic): (&Self, &Self::DynamicParams),
        (creation, dynamic): (&Self, &Self::DynamicParams),
    ) -> bool {{
        match slot {{
{material_changes}        }}
    }}"
    )
}

fn emit_plugin_lib_rs(
    bundle: &CompiledAssetBundle,
    pascal: &str,
    embedded_file: &str,
    hashes: [u32; 3],
) -> String {
    let creation_struct = format!("{pascal}CreationParams");
    let dynamic_struct = format!("{pascal}DynamicParams");
    let ext_struct = format!("{pascal}MaterialExt");
    let plugin_struct = format!("{pascal}Plugin");

    let [vtx_uuid, frag_uuid] = shader_uuids(hashes);

    let FormattedParamStructs {
        creation_fields,
        creation_defaults,
        dynamic_fields,
        dynamic_defaults,
        lookup_arms,
        creation_consts,
        dynamic_consts,
    } = format_param_structs(bundle);

    let mat_ext_defs = emit_rust_material_ext_defs(bundle, pascal, &vtx_uuid, &frag_uuid);
    let regions = emit_regions(bundle, pascal);
    let scene_methods = emit_scene_methods(bundle);
    let build_mat_ext_body = emit_build_material_ext_body(bundle, pascal);
    let asset_name = &bundle.project.asset_name;
    let geometry_changes = dynamic_geometry_comparison(bundle);
    let occlusion_queries = emit_occlusion_queries(bundle);
    let display_name = asset_name.replace(['\r', '\n'], " ");
    let preamble = lib_rs_preamble();

    format!(
        r"//! Auto-generated Bevy `0.20.1` procedural asset plugin for `{display_name}`.
//! Generated by `bevy_blender_nodes_compiler` `{VERSION}`.
{preamble}

{mat_ext_defs}

/// `ExecStage::CpuCreation` parameters for `{display_name}`.
#[derive(Component, Reflect, Clone, PartialEq, Debug)]
#[reflect(Component, Default)]
pub struct {creation_struct} {{
{creation_fields}}}

impl Default for {creation_struct} {{
    fn default() -> Self {{
        Self {{
{creation_defaults}        }}
    }}
}}

/// Dynamic pose, F-Curve driver, `GpuVertex`, and `GpuFragment` OpenPBR parameters for `{display_name}`.
#[derive(Component, Reflect, Clone, PartialEq, Debug)]
#[reflect(Component, Default)]
pub struct {dynamic_struct} {{
{dynamic_fields}}}

impl Default for {dynamic_struct} {{
    fn default() -> Self {{
        Self {{
{dynamic_defaults}        }}
    }}
}}

impl {dynamic_struct} {{
{dynamic_consts}}}

impl {creation_struct} {{
{creation_consts}
    /// Reads a parameter by its Blender name for scalar driver and shader inputs.
    pub fn lookup_param(&self, dynamic: &{dynamic_struct}, name: &str) -> f32 {{
        match name {{
{lookup_arms}            _ => 0.0_f32,
        }}
    }}
}}

impl CompiledNodeAsset for {creation_struct} {{
    type DynamicParams = {dynamic_struct};
    type Regions = {pascal}Regions;
    type MaterialExt = {ext_struct};

    const CODEGEN_VERSION: u32 = {CODEGEN_VERSION};
    const ASSET_NAME: &'static str = {asset_name:?};
    const VERTEX_SHADER_HANDLE: Handle<Shader> = VERTEX_SHADER_HANDLE;
    const FRAGMENT_SHADER_HANDLE: Handle<Shader> = FRAGMENT_SHADER_HANDLE;
    const VERTEX_WESL: &'static str = VERTEX_WESL_SOURCE;
    const FRAGMENT_WESL: &'static str = FRAGMENT_WESL_SOURCE;
    const EXTRA_VERTEX_ATTRIBUTES: &'static [ExtraVertexAttrSpec] = EXTRA_VERTEX_ATTRIBUTES;
    const MORPH_TARGET_NAMES: &'static [&'static str] = MORPH_TARGET_NAMES;
    {occlusion_queries}

    fn dynamic_geometry_changed(previous: &Self::DynamicParams, current: &Self::DynamicParams) -> bool {{
        {geometry_changes}
    }}

    {embedded_file}

    fn static_context() -> Arc<StaticAssetContext> {{
        Arc::clone(static_asset_context())
    }}

{scene_methods}

    fn build_material_ext(
        &self,
        dynamic: &Self::DynamicParams,
        material_index: u32,
        morph_weights: [f32; 4],
        extra_textures: &BTreeMap<String, Handle<Image>>,
    ) -> Self::MaterialExt {{
{build_mat_ext_body}    }}
}}
{regions}",
    ) + &emit_plugin_struct_tail(&plugin_struct, &creation_struct, &dynamic_struct)
}

fn emit_plugin_struct_tail(
    plugin_struct: &str,
    creation_struct: &str,
    dynamic_struct: &str,
) -> String {
    format!(
        r"
/// Bevy `0.20.1` plugin registering `{creation_struct}`, `{dynamic_struct}`, WESL shaders,
/// OpenPBR `ExtendedMaterial`, and the systems that evaluate the node graph.
#[derive(Default, Clone, Debug)]
pub struct {plugin_struct} {{
    /// Optional directory containing external asset sidecars.
    pub pack_config: Option<AssetPackConfig>,
}}

impl {plugin_struct} {{
    /// Uses an external directory for asset sidecars.
    pub fn with_pack_dir(dir: impl Into<std::path::PathBuf>) -> Self {{
        Self {{
            pack_config: Some(AssetPackConfig::new(dir)),
        }}
    }}
}}

impl Plugin for {plugin_struct} {{
    fn build(&self, app: &mut App) {{
        app.register_type::<{creation_struct}>()
            .register_type::<{dynamic_struct}>()
            .add_plugins(CompiledNodePlugin::<{creation_struct}>::new(
                self.pack_config.clone(),
            ));
    }}
}}
"
    )
}

/// Converts an arbitrary Blender asset name into a valid Rust `PascalCase` type identifier.
pub fn to_pascal_case(raw: &str) -> String {
    let mut out = String::new();
    let mut cap = true;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            if out.is_empty() && ch.is_ascii_digit() {
                out.push('A');
            }
            if cap {
                out.push(ch.to_ascii_uppercase());
                cap = false;
            } else {
                out.push(ch);
            }
        } else {
            cap = true;
        }
    }
    if out.is_empty() {
        "ProceduralAsset".to_string()
    } else {
        out
    }
}
