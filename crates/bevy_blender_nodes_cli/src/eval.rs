//! Fast CPU evaluation subcommands (`eval` and `eval-shader`) for parity testing against Blender.

use crate::set_inputs;
use anyhow::{Context, bail, ensure};
use bevy_blender_nodes_compiler::{
    RegionCache, analyze_project,
    codegen::{wesl_fragment::emit_fragment_wesl, wesl_vertex::emit_vertex_wesl},
    default_param_map, eval_full_geometry, eval_regions,
};
use bevy_blender_nodes_core::{AttrColumn, GeoData, PointTable, domain::packed::PackedLibrary};
use bevy_blender_nodes_ir::{
    AttrDomainIr, DiagnosticSeverity, ProjectIr,
    pack::{PackedMesh, load_mesh_pack},
};
use bevy_math::{Vec2, Vec3};
use openpbr_core::{
    Input, SurfaceSampleCtx,
    expr::ExprId,
    images::SampledImage,
    math::{eval_expr_vec3, eval_input_f32, eval_input_vec3},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    sync::Arc,
};

#[derive(Serialize)]
struct EvalGeoOutput {
    asset_name: String,
    materials: Vec<String>,
    instance_count: usize,
    mesh: Option<MeshOutput>,
    point_cloud: Option<PointCloudOutput>,
    curves: Vec<SplineOutput>,
}

#[derive(Serialize)]
struct MeshOutput {
    positions: Vec<[f32; 3]>,
    edges: Vec<[u32; 2]>,
    face_offsets: Vec<u32>,
    face_corners: Vec<u32>,
    corner_uvs: Vec<[f32; 2]>,
    /// Index into `materials` for each material slot of the mesh.
    material_slots: Vec<u16>,
    /// Slot of each face. One past the last slot shows the material of the last.
    face_materials: Vec<u16>,
    face_smooth: Vec<bool>,
    attributes: Vec<AttrOutput>,
}

#[derive(Serialize)]
struct PointCloudOutput {
    positions: Vec<[f32; 3]>,
    radii: Vec<f32>,
    attributes: Vec<AttrOutput>,
}

#[derive(Serialize)]
struct SplineOutput {
    control_point_count: usize,
    positions: Vec<[f32; 3]>,
    radii: Vec<f32>,
    tilts: Vec<f32>,
    cyclic: bool,
    attributes: Vec<AttrOutput>,
}

#[derive(Serialize)]
struct AttrOutput {
    domain: &'static str,
    name: String,
    data_type: &'static str,
    values: serde_json::Value,
}

fn domain_str(domain: AttrDomainIr) -> &'static str {
    match domain {
        AttrDomainIr::Point => "POINT",
        AttrDomainIr::Edge => "EDGE",
        AttrDomainIr::Face => "FACE",
        AttrDomainIr::Corner => "CORNER",
        AttrDomainIr::Curve => "CURVE",
        AttrDomainIr::Instance => "INSTANCE",
    }
}

fn is_internal_attr(name: &str) -> bool {
    name.starts_with('\0')
        || name.starts_with("_cap_")
        || name == "_extrude_top"
        || name == "_extrude_side"
}

fn serialize_attrs(attrs: &BTreeMap<(AttrDomainIr, String), AttrColumn>) -> Vec<AttrOutput> {
    let mut out = Vec::new();
    for ((domain, name), col) in attrs {
        if is_internal_attr(name) {
            continue;
        }
        let (data_type, values) = match col {
            AttrColumn::Float(v) => ("FLOAT", serde_json::json!(v)),
            AttrColumn::Int(v) => ("INT", serde_json::json!(v)),
            AttrColumn::Bool(v) => ("BOOLEAN", serde_json::json!(v)),
            AttrColumn::Vec3(v) => {
                let arr: Vec<[f32; 3]> = v.iter().map(Vec3::to_array).collect();
                ("FLOAT_VECTOR", serde_json::json!(arr))
            }
            AttrColumn::Color(v) => ("FLOAT_COLOR", serde_json::json!(v)),
            AttrColumn::Quat(v) => {
                let arr: Vec<[f32; 4]> = v.iter().map(|q| [q.w, q.x, q.y, q.z]).collect();
                ("QUATERNION", serde_json::json!(arr))
            }
            AttrColumn::Mat4(v) => {
                let arr: Vec<[f32; 16]> = v.iter().map(bevy_math::Mat4::to_cols_array).collect();
                ("FLOAT4X4", serde_json::json!(arr))
            }
        };
        out.push(AttrOutput {
            domain: domain_str(*domain),
            name: name.clone(),
            data_type,
            values,
        });
    }
    out
}

fn serialize_mesh(table: &PointTable) -> MeshOutput {
    MeshOutput {
        positions: table.positions.iter().map(Vec3::to_array).collect(),
        edges: table.edges.clone(),
        face_offsets: table.face_offsets.clone(),
        face_corners: table.face_corners.clone(),
        corner_uvs: table.corner_uvs.clone(),
        material_slots: table.material_slots.clone(),
        face_materials: table.face_materials.clone(),
        face_smooth: table.face_smooth.clone(),
        attributes: serialize_attrs(&table.attributes),
    }
}

fn check_mesh_parity(full: &GeoData, by_region: &GeoData) -> anyhow::Result<()> {
    let fm = full.mesh_points();
    let sm = by_region.mesh_points();
    match (fm, sm) {
        (Some(a), Some(b)) => {
            if a.positions.len() != b.positions.len()
                || a.edges.len() != b.edges.len()
                || a.face_offsets != b.face_offsets
                || a.face_corners != b.face_corners
            {
                bail!(
                    "topology of the evaluation by region diverged from full evaluation (verts {} vs {}, faces {} vs {})",
                    a.positions.len(),
                    b.positions.len(),
                    a.face_count(),
                    b.face_count()
                );
            }
            for (i, (pa, pb)) in a.positions.iter().zip(&b.positions).enumerate() {
                if pa.distance(*pb) > 1e-5 {
                    bail!("evaluated by region, vertex {i} diverged: {pa:?} vs {pb:?}");
                }
            }
        }
        (None, None) => {}
        _ => bail!("evaluated by region, mesh presence diverged from full evaluation"),
    }
    if full.instances.len() != by_region.instances.len() {
        bail!(
            "evaluated by region, the instance count diverged: {} vs {}",
            full.instances.len(),
            by_region.instances.len()
        );
    }
    Ok(())
}

/// Turns every instance into mesh geometry, or fails. Parts of packed collections come from the
/// binary pack next to `ir_path`, posed by their drivers.
fn realize(
    geo: GeoData,
    proj: &ProjectIr,
    params: &BTreeMap<String, f32>,
    ir_path: &Path,
) -> anyhow::Result<GeoData> {
    let packed = load_packed_meshes(proj, ir_path)?;
    let library = PackedLibrary {
        collections: &proj.collections,
        meshes: &proj.referenced_meshes,
        packed: &packed,
        lookup: &|name| params.get(name).copied().unwrap_or(0.0),
    };
    let geo = geo.unpack_instances(&library).context(
        "--realize-instances needs the mesh pack of the export: \
         export without --no-pack, and keep the .pack file next to the .bbn.json",
    )?;
    let geo = geo.realize_instances(&proj.collections, &proj.referenced_meshes, |_| None);
    ensure!(
        geo.instances.is_empty(),
        "{} instance(s) refer to geometry that is not in the export",
        geo.instances.len()
    );
    Ok(geo)
}

/// The meshes of the packs that exist. A part whose mesh is missing is reported when it is used.
fn load_packed_meshes(
    proj: &ProjectIr,
    ir_path: &Path,
) -> anyhow::Result<BTreeMap<u32, PackedMesh>> {
    let dir = ir_path.parent().unwrap_or(Path::new("."));
    let files: BTreeSet<_> = proj
        .collections
        .values()
        .filter_map(|c| c.binary_pack_file.as_deref())
        .collect();
    let mut meshes = BTreeMap::new();
    for path in files.iter().map(|file| dir.join(file)) {
        if path.exists() {
            let pack = load_mesh_pack(&path)
                .with_context(|| format!("reading mesh pack {}", path.display()))?;
            meshes.extend(pack.into_iter().map(|mesh| (mesh.mesh_id, mesh)));
        }
    }
    Ok(meshes)
}

pub fn cmd_eval(
    ir_path: &Path,
    out_path: &Path,
    realize_instances: bool,
    settings: &[String],
    input_mesh: Option<&Path>,
    check_regions: bool,
) -> anyhow::Result<()> {
    let mut proj = ProjectIr::load_json(ir_path)?;
    if !settings.is_empty() {
        // The analysis adds the Scene Frame input if the asset reads the timeline.
        proj.inputs = analyze_project(&proj).project.inputs;
        set_inputs::apply(&mut proj, settings)?;
    }
    let mut bundle = analyze_project(&proj);
    if let Some(path) = input_mesh {
        let json =
            fs::read(path).with_context(|| format!("reading input mesh {}", path.display()))?;
        let mesh = serde_json::from_slice(&json)
            .with_context(|| format!("{} is not a mesh", path.display()))?;
        bundle
            .set_input_mesh(mesh)
            .with_context(|| format!("{} cannot be the input mesh", path.display()))?;
    }
    if bundle.report.has_errors() {
        for d in &bundle.report.diagnostics {
            if d.severity == DiagnosticSeverity::Error {
                eprintln!(
                    "[Error] {}::{} ({}): {}",
                    d.tree, d.node, d.bl_idname, d.message
                );
            }
        }
        bail!(
            "cannot evaluate `{}` due to diagnostic error(s)",
            proj.asset_name
        );
    }

    let params = default_param_map(&bundle.project);
    let mut geo = eval_full_geometry(&bundle, &params);
    if check_regions {
        let by_region = eval_regions(&bundle, &mut RegionCache::default(), &params);
        check_mesh_parity(&geo, &by_region)?;
    }

    let raw_instance_count = geo.instances.len();
    if realize_instances && raw_instance_count > 0 {
        geo = realize(geo, &bundle.project, &params, ir_path)?;
    }

    let mesh = geo.mesh_points().and_then(|t| {
        (!t.positions.is_empty() || !t.edges.is_empty() || t.face_count() > 0)
            .then(|| serialize_mesh(t))
    });
    let point_cloud = geo.cloud_points().map(|t| PointCloudOutput {
        positions: t.positions.iter().map(Vec3::to_array).collect(),
        radii: t.radii.clone(),
        attributes: serialize_attrs(&t.attributes),
    });
    let curves = geo
        .curves
        .as_deref()
        .map(|c| {
            c.splines
                .iter()
                .map(|s| SplineOutput {
                    control_point_count: s.control_point_count,
                    positions: s.polyline.iter().map(Vec3::to_array).collect(),
                    radii: s.radii.clone(),
                    tilts: s.tilts.clone(),
                    cyclic: s.cyclic,
                    attributes: serialize_attrs(&s.attributes),
                })
                .collect()
        })
        .unwrap_or_default();

    let output = EvalGeoOutput {
        asset_name: proj.asset_name,
        materials: proj.materials.iter().map(|m| m.name.clone()).collect(),
        instance_count: raw_instance_count,
        mesh,
        point_cloud,
        curves,
    };
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(out_path, serde_json::to_vec(&output)?)
        .with_context(|| format!("writing evaluated geometry to {}", out_path.display()))?;
    Ok(())
}

#[derive(Deserialize)]
struct ShaderProbeRequest {
    probes: Vec<ShaderProbePoint>,
}

#[derive(Deserialize)]
struct ShaderProbePoint {
    uv: [f32; 2],
    object_position: [f32; 3],
    #[serde(default)]
    generated_position: Option<[f32; 3]>,
    world_position: [f32; 3],
    world_normal: [f32; 3],
    #[serde(default)]
    ndotv: Option<f32>,
    #[serde(default)]
    backfacing: bool,
    #[serde(default)]
    baked_ao: Option<f32>,
    #[serde(default)]
    object_random: f32,
    #[serde(default)]
    vec_attributes: BTreeMap<String, [f32; 3]>,
}

#[derive(Serialize)]
struct EvalShaderOutput {
    asset_name: String,
    vertex_wesl_bytes: usize,
    fragment_wesl_bytes: usize,
    materials: Vec<EvalMaterialOutput>,
}

#[derive(Serialize)]
struct EvalMaterialOutput {
    name: String,
    samples: Vec<EvalShaderSample>,
}

#[derive(Serialize)]
struct EvalShaderSample {
    base_color: [f32; 3],
    roughness: f32,
    metallic: f32,
    coat_weight: f32,
    alpha: f32,
    transmission_color: [f32; 3],
    transmission_weight: f32,
    subsurface_weight: f32,
    specular_ior: f32,
    specular_color: [f32; 3],
    anisotropy: f32,
    emission_color: [f32; 3],
    emission_luminance: f32,
    base_height: f32,
}

type SlotImages = BTreeMap<String, Arc<SampledImage>>;

fn probe_context(
    probe: &ShaderProbePoint,
    params: &BTreeMap<String, f32>,
    images: &SlotImages,
) -> SurfaceSampleCtx {
    let mut ctx = SurfaceSampleCtx {
        uv: Vec2::from_array(probe.uv),
        object_position: Vec3::from_array(probe.object_position),
        generated_position: probe.generated_position.map(Vec3::from_array),
        world_position: Vec3::from_array(probe.world_position),
        world_normal: Vec3::from_array(probe.world_normal),
        up_vector: Vec3::Z,
        ndotv: probe.ndotv.unwrap_or(1.0),
        backfacing: probe.backfacing,
        baked_ao: probe.baked_ao.unwrap_or(1.0),
        object_random: probe.object_random,
        params: params.clone(),
        images: images.clone(),
        ..SurfaceSampleCtx::default()
    };
    for (k, v) in &probe.vec_attributes {
        ctx.vec_attributes.insert(k.clone(), Vec3::from_array(*v));
    }
    ctx
}

/// Reads every material's exported texture images, keyed by material name and slot.
fn load_material_images(
    proj: &ProjectIr,
    ir_dir: &Path,
) -> anyhow::Result<BTreeMap<String, SlotImages>> {
    let mut by_path: BTreeMap<String, Arc<SampledImage>> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for mat in &proj.materials {
        let mut slots = SlotImages::new();
        for slot in &mat.textures {
            let image = if let Some(image) = by_path.get(&slot.relative_path) {
                image.clone()
            } else {
                let image = Arc::new(read_slot_image(&ir_dir.join(&slot.relative_path))?);
                by_path.insert(slot.relative_path.clone(), image.clone());
                image
            };
            slots.insert(slot.node_name.clone(), image);
        }
        out.insert(mat.name.clone(), slots);
    }
    Ok(out)
}

/// Decodes an exported texture PNG into float texels, bottom row first as Blender stores them.
fn read_slot_image(path: &Path) -> anyhow::Result<SampledImage> {
    let decoded = image::open(path)
        .with_context(|| format!("reading texture {}", path.display()))?
        .into_rgba32f();
    let (width, height) = decoded.dimensions();
    let texels = decoded
        .rows()
        .rev()
        .flat_map(|row| row.map(|p| p.0))
        .collect();
    Ok(SampledImage {
        width,
        height,
        texels,
    })
}

pub fn cmd_eval_shader(ir_path: &Path, probes_path: &Path, out_path: &Path) -> anyhow::Result<()> {
    let proj = ProjectIr::load_json(ir_path)?;
    let bundle = analyze_project(&proj);
    if bundle.report.has_errors() {
        for d in &bundle.report.diagnostics {
            if d.severity == DiagnosticSeverity::Error {
                eprintln!(
                    "[Error] {}::{} ({}): {}",
                    d.tree, d.node, d.bl_idname, d.message
                );
            }
        }
        bail!(
            "cannot evaluate shaders for `{}` due to diagnostic error(s)",
            proj.asset_name
        );
    }

    let req_bytes = fs::read(probes_path)
        .with_context(|| format!("reading probes file {}", probes_path.display()))?;
    let req: ShaderProbeRequest = serde_json::from_slice(&req_bytes)?;
    let params = default_param_map(&bundle.project);
    let images = load_material_images(&proj, ir_path.parent().unwrap_or(Path::new(".")))?;
    let vertex_wesl = emit_vertex_wesl(&bundle, "ParityAsset");
    let fragment_wesl = emit_fragment_wesl(&bundle, "ParityAsset");

    let mut materials = Vec::with_capacity(bundle.materials.len());
    for mat in &bundle.materials {
        let baked_map: BTreeMap<&str, ExprId> = mat
            .baked_textures
            .iter()
            .map(|b| (b.slot_name.as_str(), b.source_expr))
            .collect();
        let eval_vec3 = |port: &Input<[f32; 3]>, ctx: &SurfaceSampleCtx| -> [f32; 3] {
            if let Input::Texture(tex) = port
                && let Some(&expr) = baked_map.get(tex.slot_name.as_str())
            {
                return eval_expr_vec3(expr, &mat.expressions, ctx).to_array();
            }
            eval_input_vec3(port, &mat.expressions, ctx).to_array()
        };
        let eval_f32 = |port: &Input<f32>, ctx: &SurfaceSampleCtx| -> f32 {
            if let Input::Texture(tex) = port
                && let Some(&expr) = baked_map.get(tex.slot_name.as_str())
            {
                return eval_expr_vec3(expr, &mat.expressions, ctx).x;
            }
            eval_input_f32(port, &mat.expressions, ctx)
        };

        let mat_images = images.get(&mat.name).cloned().unwrap_or_default();
        let mut samples = Vec::with_capacity(req.probes.len());
        for probe in &req.probes {
            let ctx = probe_context(probe, &params, &mat_images);
            let surf = &mat.surface;
            samples.push(EvalShaderSample {
                base_color: eval_vec3(&surf.base_color, &ctx),
                roughness: eval_f32(&surf.specular_roughness, &ctx),
                metallic: eval_f32(&surf.base_metalness, &ctx),
                coat_weight: eval_f32(&surf.coat_weight, &ctx),
                alpha: eval_f32(&surf.geometry_opacity, &ctx),
                transmission_color: eval_vec3(&surf.transmission_color, &ctx),
                transmission_weight: eval_f32(&surf.transmission_weight, &ctx),
                subsurface_weight: eval_f32(&surf.subsurface_weight, &ctx),
                specular_ior: eval_f32(&surf.specular_ior, &ctx),
                specular_color: eval_vec3(&surf.specular_color, &ctx),
                anisotropy: eval_f32(&surf.specular_roughness_anisotropy, &ctx),
                emission_color: eval_vec3(&surf.emission_color, &ctx),
                emission_luminance: eval_f32(&surf.emission_luminance, &ctx),
                base_height: eval_f32(&surf.base_height, &ctx),
            });
        }
        materials.push(EvalMaterialOutput {
            name: mat.name.clone(),
            samples,
        });
    }

    let output = EvalShaderOutput {
        asset_name: proj.asset_name,
        vertex_wesl_bytes: vertex_wesl.len(),
        fragment_wesl_bytes: fragment_wesl.len(),
        materials,
    };
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(out_path, serde_json::to_vec(&output)?)
        .with_context(|| format!("writing shader samples to {}", out_path.display()))?;
    Ok(())
}
