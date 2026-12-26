//! Cross-domain 4-stage dataflow analyzer partitioning a [`ProjectIr`]'s parameters,
//! Geometry Nodes SSA instructions, F-Curve drivers, and OpenPBR `1.1.2` material graphs across:
//! - [`ExecStage::CompileTime`] (constant folding, static splines/collections, UV procedural texture baking)
//! - [`ExecStage::CpuCreation`] (seed- & topology-dependent SSA prefix cached in `CreationCache`)
//! - [`ExecStage::Simulation`] (fast dynamic SSA continuation + object/shape-key F-Curve drivers)
//! - [`ExecStage::GpuVertex`] (morph targets, hoisted tail `SetPosition`, OpenPBR `base_height`)
//! - [`ExecStage::GpuFragment`] (OpenPBR `1.1.2` fragment evaluation onto Bevy `0.20.1` `PbrInput`)

use crate::{
    geo_lower::{GeoInstr, GeoReg, GeoSsaProgram, lower_geometry_project},
    shader_lower::{CompiledBakedTexture, DisplacementSpace, lower_material_with_clock},
};
use bevy_blender_nodes_ir::{
    AlphaModeIr, AssetInputIr, CompilerDiagnostic, ExecStage, InvalidMesh, MaterialIr,
    MaterialTextureSlotIr, MeshIr, ProjectIr, ValueType,
};
use openpbr_core::{
    Input, OpenPbrSurface, TextureBinding, TextureEncoding, TextureSwizzle, WrapMode,
    expr::{ExprDependencies, ExprGraph, ExprId, ExprNode, GENERATED_ATTRIBUTE, GeometryInput},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Per-input dataflow classification report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "an input can independently affect any subset of the four execution stages"
)]
pub struct InputClassification {
    /// Original input metadata.
    pub input: AssetInputIr,
    /// Primary stage owning this parameter (`CpuCreation`, `Simulation`, `GpuVertex`, `GpuFragment`, or `CompileTime`).
    pub primary_stage: ExecStage,
    /// `true` when changing this input requires re-evaluating `CpuCreation`.
    pub affects_cpu_creation: bool,
    /// Changing this input updates CPU instance/geometry data or shape-key weights.
    pub affects_dynamic_geometry: bool,
    /// `true` when this input drives dynamic pose, F-Curve transforms/shape-keys, hoisted `SetPosition`, or `base_height`.
    pub affects_gpu_vertex: bool,
    /// `true` when this input drives fragment-stage OpenPBR material expressions.
    pub affects_gpu_fragment: bool,
}

/// Resolved texture binding strategy for a single material slot.
#[derive(Debug, Clone)]
pub struct MaterialTextureBindings {
    /// Texture slot bound to `StandardMaterial::base_color_texture` (sampled as `base_albedo_sample`).
    pub std_base_color: Option<ResolvedTexSlot>,
    /// Texture slot bound to `StandardMaterial::metallic_roughness_texture` + `occlusion_texture`.
    pub std_orm: Option<ResolvedTexSlot>,
    /// Texture slot bound to `StandardMaterial::normal_map_texture`.
    pub std_normal_map: Option<ResolvedTexSlot>,
    /// Auxiliary 2D textures bound on `<Asset>MaterialExt` at `@binding(101..)`.
    pub extra_slots: Vec<ResolvedTexSlot>,
}

/// Concrete texture file or compile-time baked image resolved for a material.
#[derive(Debug, Clone)]
pub struct ResolvedTexSlot {
    /// Logical texture slot name (`TextureBinding::slot_name`).
    pub key: String,
    /// Relative PNG path inside the asset pack directory.
    pub relative_path: String,
    /// `true` for sRGB color data; `false` for linear / tangent-normal data.
    pub is_srgb: bool,
    /// Sampler wrap mode.
    pub wrap: WrapMode,
    /// Optional compile-time baked RGBA8 image.
    pub baked: Option<openpbr_core::BakedRgba8Image>,
}

/// Lowered and analyzed OpenPBR `1.1.2` material entry inside a [`CompiledAssetBundle`].
#[derive(Debug, Clone)]
pub struct CompiledMaterialEntry {
    /// Material name.
    pub name: String,
    /// Render both front and back faces.
    pub double_sided: bool,
    /// Transparency mode.
    pub alpha_mode: AlphaModeIr,
    /// Lowered OpenPBR `1.1.2` surface.
    pub surface: OpenPbrSurface,
    /// Lowered procedural expression DAG.
    pub expressions: ExprGraph,
    /// Compile-time baked static UV textures.
    pub baked_textures: Vec<CompiledBakedTexture>,
    /// Resolved `StandardMaterial` vs `MaterialExt` texture assignments.
    pub tex_bindings: MaterialTextureBindings,
    /// Parameters referenced by `surface.base_height` (`GpuVertex`).
    pub vertex_displacement_params: BTreeSet<String>,
    /// Parameters referenced by fragment OpenPBR ports (`GpuFragment`).
    pub fragment_params: BTreeSet<String>,
    /// Whether this material reads [`GeometryInput::BakedAmbientOcclusion`].
    pub uses_baked_ao: bool,
    /// Fixed world hemisphere for AO against other instances of this asset.
    pub directional_ao: Option<bevy_blender_nodes_ir::DirectionalOcclusion>,
    /// Coordinate space in which to apply the surface height.
    pub displacement_space: DisplacementSpace,
}

impl CompiledMaterialEntry {
    /// Whether procedural geometry needs a UV tangent frame for this material.
    ///
    /// Check both normal layers and the whole expression arena. A tangent-space normal map
    /// can feed a world-space bump expression even when the final port uses world space.
    pub fn requires_tangents(&self) -> bool {
        let surface = &self.surface;
        let uses_frame = |input: &Input<[f32; 3]>, space| {
            space == openpbr_core::NormalSpace::Tangent
                && !matches!(input, Input::Constant([0., 0., 1.]))
        };
        self.tex_bindings.std_normal_map.is_some()
            || uses_frame(&surface.geometry_normal, surface.geometry_normal_space)
            || uses_frame(
                &surface.geometry_coat_normal,
                surface.geometry_coat_normal_space,
            )
            || !matches!(surface.geometry_tangent, Input::Constant([1., 0., 0.]))
            || !matches!(surface.specular_roughness_anisotropy, Input::Constant(0.))
            || self.expressions.nodes.iter().any(|e| {
                matches!(
                    e,
                    ExprNode::TangentNormalMap { .. }
                        | ExprNode::Geometry(GeometryInput::WorldTangent)
                )
            })
    }
}

/// Asset-wide GPU shader layout shared across `MaterialExt`, `vertex.wesl`, and `fragment.wesl`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GpuShaderLayout {
    /// Ordered unique dynamic parameter `(name, default_value)` pairs packed into `params_0..params_k: Vec4`.
    pub uniform_params: Vec<(String, f32)>,
    /// Ordered unique shape-key morph target names (up to 4) bound at `@location(8..)`.
    pub morph_targets: Vec<String>,
    /// Ordered unique custom vertex attribute names forwarded from mesh to shader.
    pub custom_attributes: Vec<String>,
    /// Attributes whose alpha channel is read; these are bound as `vec4<f32>`.
    pub alpha_attributes: BTreeSet<String>,
    /// Ordered unique auxiliary 2D texture slot keys bound at `@binding(101 + 2*i)` / `@binding(102 + 2*i)`.
    pub extra_texture_keys: Vec<String>,
    /// Whether any material reads [`GeometryInput::BakedAmbientOcclusion`] (`_bbn_baked_ao`).
    pub needs_baked_ao_attribute: bool,
}

impl GpuShaderLayout {
    /// Returns the number of `Vec4` uniform vectors needed to pack [`Self::uniform_params`].
    pub const fn param_vec4_count(&self) -> usize {
        self.uniform_params.len().div_ceil(4)
    }

    /// Resolves `param_name` to its `(vec4_index, component_char)` inside `params_{i}.{xyzw}`.
    pub fn find_param_slot(&self, param_name: &str) -> Option<(usize, char)> {
        let idx = self
            .uniform_params
            .iter()
            .position(|(n, _)| n == param_name)?;
        let ch = match idx % 4 {
            0 => 'x',
            1 => 'y',
            2 => 'z',
            _ => 'w',
        };
        Some((idx / 4, ch))
    }

    /// Resolves an auxiliary texture key to its `extra_tex_{idx}` index (`0..`).
    pub fn find_extra_texture_index(&self, key: &str) -> Option<usize> {
        self.extra_texture_keys.iter().position(|k| k == key)
    }
}

/// Summary report produced by [`analyze_project`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StageAnalysisReport {
    /// Exported asset name.
    pub asset_name: String,
    /// Number of static referenced curve splines embedded at compile time.
    pub compile_time_curves: usize,
    /// Number of prototype collection entries embedded at compile time.
    pub compile_time_collection_entries: usize,
    /// Number of compile-time baked static UV procedural textures/normal maps.
    pub compile_time_baked_textures: usize,
    /// Number of lowered OpenPBR `1.1.2` materials.
    pub compile_time_materials: usize,
    /// Number of SSA instructions in `ExecStage::CpuCreation`.
    pub cpu_creation_ssa_ops: usize,
    /// Number of SSA instructions in the downstream `DynamicPose` continuation.
    pub dynamic_pose_ssa_ops: usize,
    /// Whether a tail `SetPosition` node was hoisted from CPU into `vertex.wesl` (`GpuVertex`).
    pub hoisted_gpu_vertex_set_position: bool,
    /// Per-input classifications.
    pub inputs: Vec<InputClassification>,
    /// Compiler diagnostics (`Error`, `Warning`, `StaticBakeInfo`).
    pub diagnostics: Vec<CompilerDiagnostic>,
}

impl StageAnalysisReport {
    /// Returns `true` if any diagnostic has [` bevy_blender_nodes_ir::DiagnosticSeverity::Error`].
    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.severity == bevy_blender_nodes_ir::DiagnosticSeverity::Error)
    }
}

/// Complete analyzed compilation unit consumed by the SSA interpreter and Bevy plugin codegen.
#[derive(Debug, Clone)]
pub struct CompiledAssetBundle {
    /// Source project IR.
    pub project: ProjectIr,
    /// Lowered Geometry Nodes SSA program.
    pub geo_ssa: GeoSsaProgram,
    /// Final geometry register evaluated on the CPU (upstream of any hoisted `GpuVertex` `SetPosition`).
    pub cpu_final_output: GeoReg,
    /// Optional `SetPosition.offset` SSA register hoisted into `vertex.wesl` (`GpuVertex`).
    pub hoisted_vertex_offset: Option<GeoReg>,
    /// SSA registers belonging to `ExecStage::CpuCreation`.
    pub creation_stage_regs: BTreeSet<GeoReg>,
    /// `GeoData`-producing registers cached across the `CpuCreation` -> `DynamicPose` boundary.
    pub boundary_geo_regs: Vec<GeoReg>,
    /// SSA registers evaluated during `evaluate_dynamic` (`DynamicPose`).
    pub dynamic_stage_regs: BTreeSet<GeoReg>,
    /// Lowered OpenPBR `1.1.2` materials.
    pub materials: Vec<CompiledMaterialEntry>,
    /// Unified GPU uniform, vertex-attribute, morph-target, and extra-texture layout.
    pub gpu_layout: GpuShaderLayout,
    /// Stage analysis and diagnostic report.
    pub report: StageAnalysisReport,
}

impl CompiledAssetBundle {
    /// Replaces the mesh that enters the graph at its Group Input. The next evaluation uses it.
    ///
    /// The compiled program does not depend on this mesh, so nothing is analyzed again.
    ///
    /// # Errors
    ///
    /// Returns the first rule of [`MeshIr::validate`] that `mesh` breaks, and keeps the old mesh.
    pub fn set_input_mesh(&mut self, mesh: MeshIr) -> Result<(), InvalidMesh> {
        mesh.validate()?;
        self.project.input_mesh = Some(mesh);
        Ok(())
    }
}

fn validate_asset_inputs(project: &ProjectIr, diagnostics: &mut Vec<CompilerDiagnostic>) {
    let mut names = BTreeSet::new();
    let mut fields = BTreeSet::new();
    for input in &project.inputs {
        let issue = if matches!(input.value_type, ValueType::Collection | ValueType::Object)
            && (!matches!(
                input.source,
                bevy_blender_nodes_ir::InputSourceIr::ModifierSocket { .. }
            ) || input.default_value.as_str().is_none())
        {
            "expected an object or collection datablock on a modifier socket".into()
        } else if !matches!(
            input.value_type,
            ValueType::Float
                | ValueType::Int
                | ValueType::Bool
                | ValueType::Vec3
                | ValueType::Color
                | ValueType::Rotation
                | ValueType::Matrix
                | ValueType::String
                | ValueType::Menu
                | ValueType::Collection
                | ValueType::Object
        ) {
            format!("unsupported exposed parameter type {:?}", input.value_type)
        } else if !names.insert(&input.name) {
            format!("duplicate input name {:?}", input.name)
        } else if syn::parse_str::<syn::Ident>(&input.rust_ident).is_err()
            || !fields.insert(&input.rust_ident)
        {
            format!(
                "invalid or duplicate Rust field identifier {:?}",
                input.rust_ident
            )
        } else if input.value_type == ValueType::Menu && input.default_value.as_str().is_none() {
            "expected a menu item name as the Menu input value".into()
        } else {
            if input.value_type == ValueType::String {
                diagnostics.push(CompilerDiagnostic {
                    severity: bevy_blender_nodes_ir::DiagnosticSeverity::Warning,
                    tree: project.root_geo_tree.clone(),
                    node: input.name.clone(),
                    bl_idname: "NodeTreeInterface".into(),
                    message: format!(
                        "String input is fixed at its exported value {:?}: the plugin has no \
                         field for it",
                        input.default_value.as_str().unwrap_or_default()
                    ),
                });
            }
            continue;
        };
        diagnostics.push(CompilerDiagnostic {
            severity: bevy_blender_nodes_ir::DiagnosticSeverity::Error,
            tree: project.root_geo_tree.clone(),
            node: input.name.clone(),
            bl_idname: "NodeTreeInterface".into(),
            message: issue,
        });
    }
}

fn validate_attribute_layout(
    project: &ProjectIr,
    morphs: usize,
    attributes: usize,
    diagnostics: &mut Vec<CompilerDiagnostic>,
) {
    let issue = if morphs > 4 {
        format!("the Bevy material binding supports four driven morph targets; found {morphs}")
    } else if attributes > 5 || morphs + attributes > 8 {
        format!(
            "cannot bind {morphs} morph targets and {attributes} custom attributes in the available vertex and varying locations"
        )
    } else {
        return;
    };
    diagnostics.push(CompilerDiagnostic {
        severity: bevy_blender_nodes_ir::DiagnosticSeverity::Error,
        tree: project.asset_name.clone(),
        node: "Vertex attributes".into(),
        bl_idname: "Mesh".into(),
        message: issue,
    });
}

/// Parameters feeding any topology or stochastic creation anchor reachable from the output.
fn collect_creation_params(geo_ssa: &GeoSsaProgram) -> BTreeSet<String> {
    let full_reachable = geo_ssa.reachable_from(geo_ssa.final_output);
    let mut creation_params = BTreeSet::new();
    for &r in &full_reachable {
        if let Some(instr) = geo_ssa.instructions.get(r.0 as usize)
            && instr.is_creation_anchor()
        {
            creation_params.extend(geo_ssa.param_dependencies(r));
        }
    }
    creation_params
}

/// Lowers and analyzes a complete [`ProjectIr`], partitioning Geometry Nodes, F-Curve drivers,
/// and OpenPBR materials across the 4 execution stages by pure dataflow.
pub fn analyze_project(project: &ProjectIr) -> CompiledAssetBundle {
    let mut resolved = project.clone();
    let mut diagnostics = crate::driver_names::resolve(&mut resolved);
    let (geo_ssa, geometry_diagnostics) = lower_geometry_project(&resolved);
    diagnostics.extend(geometry_diagnostics);
    let clock = crate::geo_lower::scene_time::frame_input(&resolved);

    // 1. Identify pure creation parameters by checking all topology/stochastic creation anchors:
    let creation_params = collect_creation_params(&geo_ssa);

    // 2. Check if the root output is a hoistable tail `SetPosition` (`ExecStage::GpuVertex`):
    let (cpu_final_output, hoisted_vertex_offset) =
        try_hoist_tail_set_position(&geo_ssa, &creation_params);

    // 3. Compute the exact `CpuCreation` vs `DynamicPose` SSA cut on `cpu_final_output`:
    let (creation_stage_regs, boundary_geo_regs, dynamic_stage_regs) =
        compute_ssa_stage_cut(&geo_ssa, cpu_final_output, &creation_params);

    let cpu_dynamic_params: BTreeSet<String> = geo_ssa
        .param_dependencies(cpu_final_output)
        .difference(&creation_params)
        .cloned()
        .collect();
    let hoisted_vtx_params: BTreeSet<String> = hoisted_vertex_offset
        .map(|r| geo_ssa.param_dependencies(r))
        .unwrap_or_default();

    // 4. Lower all materials to OpenPBR 1.1.2 + bake eligible static UV procedural subgraphs:
    let (
        materials,
        all_vtx_disp_params,
        all_frag_params,
        shader_attributes,
        needs_baked_ao,
        total_baked_textures,
    ) = lower_all_project_materials(&resolved, clock.as_ref(), &mut diagnostics);

    // Keep shader and geometry time on a single caller-controlled frame.
    // Disconnected clocks must not change the generated plugin API.
    if let Some(frame) = clock
        && !resolved.inputs.iter().any(|i| i.source == frame.source)
        && (all_vtx_disp_params.contains(&frame.name)
            || all_frag_params.contains(&frame.name)
            || geo_ssa
                .param_dependencies(geo_ssa.final_output)
                .contains(&frame.name))
    {
        resolved.inputs.push(frame);
    }
    let project = &resolved;
    validate_asset_inputs(project, &mut diagnostics);

    // 5. Collect F-Curve driver parameter & morph-target dependencies across root & collection parts:
    let (driver_params, morph_targets) = collect_object_and_morph_drivers(project);

    validate_attribute_layout(
        project,
        morph_targets.len(),
        shader_attributes.len(),
        &mut diagnostics,
    );

    // 6. Build unified `GpuShaderLayout`:
    let gpu_layout = build_gpu_shader_layout(
        project,
        &hoisted_vtx_params,
        &all_vtx_disp_params,
        &all_frag_params,
        morph_targets,
        shader_attributes,
        needs_baked_ao,
        &materials,
    );

    // 7. Classify every declared `AssetInputIr`:
    let input_classifications = classify_project_inputs(
        project,
        &creation_params,
        &cpu_dynamic_params,
        &driver_params,
        &hoisted_vtx_params,
        &all_vtx_disp_params,
        &all_frag_params,
    );

    let cpu_creation_ops = creation_stage_regs
        .iter()
        .filter(|r| !is_compile_time_const_instr(geo_ssa.instructions.get(r.0 as usize)))
        .count();

    let report = StageAnalysisReport {
        asset_name: project.asset_name.clone(),
        compile_time_curves: project
            .referenced_curves
            .values()
            .map(|c| c.splines.len())
            .sum(),
        compile_time_collection_entries: project
            .collections
            .values()
            .map(|c| c.entries.len())
            .sum(),
        compile_time_baked_textures: total_baked_textures,
        compile_time_materials: materials.len(),
        cpu_creation_ssa_ops: cpu_creation_ops,
        dynamic_pose_ssa_ops: dynamic_stage_regs.len(),
        hoisted_gpu_vertex_set_position: hoisted_vertex_offset.is_some(),
        inputs: input_classifications,
        diagnostics,
    };

    CompiledAssetBundle {
        project: resolved,
        geo_ssa,
        cpu_final_output,
        hoisted_vertex_offset,
        creation_stage_regs,
        boundary_geo_regs,
        dynamic_stage_regs,
        materials,
        gpu_layout,
        report,
    }
}

/// Builds a map of parameter defaults across `project`. Pass [`CompiledAssetBundle::project`] to
/// include the Scene Frame input, which the analysis adds.
pub fn default_param_map(project: &ProjectIr) -> BTreeMap<String, f32> {
    project
        .inputs
        .iter()
        .filter(|i| !matches!(i.value_type, ValueType::Collection | ValueType::Object))
        .map(|i| (i.name.clone(), i.default_value.as_f32()))
        .collect()
}

const fn is_compile_time_const_instr(instr: Option<&GeoInstr>) -> bool {
    matches!(
        instr,
        Some(
            GeoInstr::ConstFloat(_)
                | GeoInstr::ConstInt(_)
                | GeoInstr::ConstBool(_)
                | GeoInstr::ConstVec3(_)
                | GeoInstr::ConstMat4(_)
                | GeoInstr::ObjectInfoGeometry { .. }
                | GeoInstr::CollectionInfo { .. }
        )
    )
}

fn try_hoist_tail_set_position(
    prog: &GeoSsaProgram,
    creation_params: &BTreeSet<String>,
) -> (GeoReg, Option<GeoReg>) {
    let Some(GeoInstr::SetPosition {
        geo,
        selection: None,
        position: None,
        offset: Some(offset_reg),
    }) = prog.instructions.get(prog.final_output.0 as usize)
    else {
        return (prog.final_output, None);
    };

    if produces_instances_recursive(prog, *geo) {
        return (prog.final_output, None);
    }

    let offset_deps = prog.param_dependencies(*offset_reg);
    let has_dynamic_param = offset_deps.iter().any(|p| !creation_params.contains(p));
    if has_dynamic_param && can_lower_geo_field_to_wgsl(prog, *offset_reg) {
        (*geo, Some(*offset_reg))
    } else {
        (prog.final_output, None)
    }
}

fn produces_instances_recursive(prog: &GeoSsaProgram, reg: GeoReg) -> bool {
    for r in prog.reachable_from(reg) {
        if matches!(
            prog.instructions.get(r.0 as usize),
            Some(
                GeoInstr::InstanceOnPoints { .. }
                    | GeoInstr::CollectionInfo { .. }
                    | GeoInstr::TranslateInstances { .. }
                    | GeoInstr::RotateInstances { .. }
                    | GeoInstr::ScaleInstances { .. }
            )
        ) {
            return true;
        }
    }
    false
}

/// Checks whether a Geometry Nodes field expression `reg` can be emitted directly into `vertex.wesl`.
pub fn can_lower_geo_field_to_wgsl(prog: &GeoSsaProgram, root: GeoReg) -> bool {
    prog.reachable_from(root).into_iter().all(|reg| {
        prog.instructions
            .get(reg.0 as usize)
            .is_some_and(crate::codegen::wesl_vertex::supports_vertex_instruction)
    })
}

fn compute_ssa_stage_cut(
    prog: &GeoSsaProgram,
    cpu_final: GeoReg,
    creation_params: &BTreeSet<String>,
) -> (BTreeSet<GeoReg>, Vec<GeoReg>, BTreeSet<GeoReg>) {
    let reachable = prog.reachable_from(cpu_final);
    let is_creation_inv = |r: GeoReg| prog.param_dependencies(r).is_subset(creation_params);

    if is_creation_inv(cpu_final) {
        return (reachable, vec![cpu_final], BTreeSet::new());
    }

    let mut dynamic_regs = BTreeSet::new();
    for &r in &reachable {
        if !is_creation_inv(r) {
            dynamic_regs.insert(r);
        }
    }

    let zone_owned = crate::geo_lower::zones_vol::collect_owned_body_regs(
        prog,
        (0..prog.instructions.len() as u32).map(GeoReg),
    );
    let mut boundary_set = BTreeSet::new();
    for &dr in &dynamic_regs {
        if let Some(instr) = prog.instructions.get(dr.0 as usize) {
            for dep in instr.operand_regs() {
                if let Some(dep_instr) = prog.instructions.get(dep.0 as usize)
                    && dep_instr.produces_geometry()
                    && !zone_owned.contains(&dep)
                    && is_creation_inv(dep)
                {
                    boundary_set.insert(dep);
                }
            }
        }
    }

    let mut creation_regs = BTreeSet::new();
    for &b in &boundary_set {
        creation_regs.extend(prog.reachable_from(b));
    }

    // Any creation-invariant non-geometry helper registers referenced by `dynamic_regs` that are
    // not already in `creation_regs` are evaluated inline inside `evaluate_dynamic`:
    let mut extra_dyn_helpers = BTreeSet::new();
    for &dr in &dynamic_regs {
        if let Some(instr) = prog.instructions.get(dr.0 as usize) {
            for dep in instr.operand_regs() {
                collect_non_boundary_helpers(prog, dep, &boundary_set, &mut extra_dyn_helpers);
            }
        }
    }
    dynamic_regs.extend(extra_dyn_helpers);

    (
        creation_regs,
        boundary_set.into_iter().collect(),
        dynamic_regs,
    )
}

fn collect_non_boundary_helpers(
    prog: &GeoSsaProgram,
    r: GeoReg,
    boundary: &BTreeSet<GeoReg>,
    out: &mut BTreeSet<GeoReg>,
) {
    if boundary.contains(&r) || !out.insert(r) {
        return;
    }
    if let Some(instr) = prog.instructions.get(r.0 as usize) {
        for dep in instr.operand_regs() {
            collect_non_boundary_helpers(prog, dep, boundary, out);
        }
    }
}

fn lower_and_classify_material(
    mat: &MaterialIr,
    project: &ProjectIr,
    clock: Option<&AssetInputIr>,
    diagnostics: &mut Vec<CompilerDiagnostic>,
) -> CompiledMaterialEntry {
    let mut directional_ao = None;
    let mut displacement_space = DisplacementSpace::World;
    let (mut surface, expressions, baked_textures) =
        if let (Some(opbr), Some(exprs)) = (&mat.openpbr, &mat.expressions) {
            (opbr.clone(), exprs.clone(), Vec::new())
        } else if mat.raw_blender_tree.is_some() {
            let lowered = lower_material_with_clock(mat, &project.shader_groups, clock);
            diagnostics.extend(lowered.diagnostics);
            directional_ao = lowered.directional_ao;
            displacement_space = lowered.displacement_space;
            (lowered.surface, lowered.expressions, lowered.baked_textures)
        } else {
            let mut s = OpenPbrSurface::new(&mat.name);
            s.double_sided = mat.double_sided;
            (s, ExprGraph::new(), Vec::new())
        };

    surface.double_sided = mat.double_sided;
    let vdisp_deps = displacement_dependencies(
        &mat.name,
        &surface.base_height,
        displacement_space,
        &expressions,
        diagnostics,
    );

    let frag_params = collect_surface_fragment_params(&surface, &expressions);
    let uses_baked_ao = expressions
        .nodes
        .iter()
        .any(|n| matches!(n, ExprNode::Geometry(GeometryInput::BakedAmbientOcclusion)));

    let tex_bindings = classify_material_textures(
        &mat.textures,
        &baked_textures,
        &surface,
        &expressions,
        &vdisp_deps.textures,
    );

    CompiledMaterialEntry {
        name: mat.name.clone(),
        double_sided: mat.double_sided,
        alpha_mode: mat.alpha_mode,
        surface,
        expressions,
        baked_textures,
        tex_bindings,
        vertex_displacement_params: vdisp_deps.params,
        fragment_params: frag_params,
        uses_baked_ao,
        directional_ao,
        displacement_space,
    }
}

fn classify_material_textures(
    authored: &[MaterialTextureSlotIr],
    baked: &[CompiledBakedTexture],
    surface: &OpenPbrSurface,
    graph: &ExprGraph,
    vertex_tex_names: &BTreeSet<String>,
) -> MaterialTextureBindings {
    let mut all_slots: BTreeMap<String, ResolvedTexSlot> = BTreeMap::new();
    for t in authored {
        all_slots.insert(
            t.node_name.clone(),
            ResolvedTexSlot {
                key: t.node_name.clone(),
                relative_path: t.relative_path.clone(),
                is_srgb: t.is_srgb,
                wrap: t.wrap,
                baked: None,
            },
        );
    }
    for b in baked {
        all_slots.insert(
            b.slot_name.clone(),
            ResolvedTexSlot {
                key: b.slot_name.clone(),
                relative_path: b.relative_path.clone(),
                is_srgb: b.is_srgb,
                wrap: WrapMode::Periodic,
                baked: Some(b.image.clone()),
            },
        );
    }

    // Bevy applies a direct base normal map before the generated material function runs.
    let normal_key =
        find_tangent_normal_slot(surface, graph).filter(|k| !vertex_tex_names.contains(k));
    let std_normal_map = normal_key.as_ref().and_then(|k| all_slots.get(k)).cloned();

    // Determine standard sRGB base_color texture slot (if identity UV everywhere and not used in vertex):
    let base_color_key = find_primary_albedo_slot(surface, graph, &all_slots)
        .filter(|k| !vertex_tex_names.contains(k) && Some(k) != normal_key.as_ref());
    let std_base_color = base_color_key
        .as_ref()
        .and_then(|k| all_slots.get(k))
        .cloned();

    // Determine standard ORM texture slot (if a single linear texture supplies R/G/B swizzles at identity UV):
    let orm_key = find_orm_slot(surface, graph, &all_slots).filter(|k| {
        !vertex_tex_names.contains(k)
            && Some(k) != normal_key.as_ref()
            && Some(k) != base_color_key.as_ref()
    });
    let std_orm = orm_key.as_ref().and_then(|k| all_slots.get(k)).cloned();

    // Every remaining referenced texture (plus any texture sampled in `@vertex` or with non-identity UV)
    // is bound as an auxiliary 2D texture on `<Asset>MaterialExt`:
    let mut referenced = collect_all_referenced_textures(surface, graph);
    for vt in vertex_tex_names {
        referenced.insert(vt.clone());
    }

    let mut extra_slots = Vec::new();
    for key in referenced {
        let is_std_only = (Some(&key) == normal_key.as_ref()
            || Some(&key) == base_color_key.as_ref()
            || Some(&key) == orm_key.as_ref())
            && !vertex_tex_names.contains(&key)
            && !has_non_identity_uv(surface, graph, &key);
        if !is_std_only && let Some(slot) = all_slots.get(&key) {
            extra_slots.push(slot.clone());
        }
    }

    MaterialTextureBindings {
        std_base_color,
        std_orm,
        std_normal_map,
        extra_slots,
    }
}

fn is_identity_uv(tb: &TextureBinding) -> bool {
    (tb.uv_scale[0] - 1.0).abs() < 1e-5
        && (tb.uv_scale[1] - 1.0).abs() < 1e-5
        && tb.uv_offset[0].abs() < 1e-5
        && tb.uv_offset[1].abs() < 1e-5
}

fn has_non_identity_uv(surface: &OpenPbrSurface, graph: &ExprGraph, key: &str) -> bool {
    // An image sampled at a computed coordinate needs its own binding.
    let computed = graph.nodes.iter().any(|node| {
        matches!(node, ExprNode::ImageTexture { tex, .. } | ExprNode::ImageBox { tex, .. } if tex.slot_name == key)
    });
    if computed {
        return true;
    }
    let mut non_id = false;
    visit_surface_textures(surface, graph, &mut |tb| {
        if tb.slot_name == key && !is_identity_uv(tb) {
            non_id = true;
        }
    });
    non_id
}

fn find_tangent_normal_slot(surface: &OpenPbrSurface, graph: &ExprGraph) -> Option<String> {
    if let Input::Texture(tb) = &surface.geometry_normal
        && surface.geometry_normal_space == openpbr_core::NormalSpace::Tangent
        && tb.encoding == TextureEncoding::TangentNormal
        && is_identity_uv(tb)
    {
        // An image used by another port must also be available for explicit shader sampling.
        let mut uses = 0;
        visit_surface_textures(surface, graph, &mut |other| {
            if other.slot_name == tb.slot_name {
                uses += 1;
            }
        });
        if uses == 1 {
            return Some(tb.slot_name.clone());
        }
    }
    None
}

fn find_primary_albedo_slot(
    surface: &OpenPbrSurface,
    graph: &ExprGraph,
    slots: &BTreeMap<String, ResolvedTexSlot>,
) -> Option<String> {
    if let Input::Texture(tb) = &surface.base_color
        && is_identity_uv(tb)
        && slots.get(&tb.slot_name).is_some_and(|s| s.is_srgb)
    {
        return Some(tb.slot_name.clone());
    }
    if let Input::Expression(id) = &surface.base_color {
        let deps = graph.dependencies(*id);
        for tname in &deps.textures {
            if slots.get(tname).is_some_and(|s| s.is_srgb)
                && !has_non_identity_uv(surface, graph, tname)
            {
                return Some(tname.clone());
            }
        }
    }
    None
}

fn find_orm_slot(
    surface: &OpenPbrSurface,
    graph: &ExprGraph,
    slots: &BTreeMap<String, ResolvedTexSlot>,
) -> Option<String> {
    let mut g_candidates = BTreeSet::new();
    let mut rb_candidates = BTreeSet::new();
    visit_surface_textures(surface, graph, &mut |tb| {
        if slots.get(&tb.slot_name).is_some_and(|s| !s.is_srgb) && is_identity_uv(tb) {
            match tb.swizzle {
                TextureSwizzle::G => {
                    g_candidates.insert(tb.slot_name.clone());
                }
                TextureSwizzle::R | TextureSwizzle::B => {
                    rb_candidates.insert(tb.slot_name.clone());
                }
                _ => {}
            }
        }
    });
    g_candidates.intersection(&rb_candidates).next().cloned()
}

fn collect_all_referenced_textures(
    surface: &OpenPbrSurface,
    graph: &ExprGraph,
) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    visit_surface_textures(surface, graph, &mut |tb| {
        set.insert(tb.slot_name.clone());
    });
    set
}

fn visit_surface_textures(
    surface: &OpenPbrSurface,
    graph: &ExprGraph,
    f: &mut dyn FnMut(&TextureBinding),
) {
    for inp in scalar_ports(surface) {
        match inp {
            Input::Texture(tb) => f(tb),
            Input::Expression(id) => {
                let mut seen = BTreeSet::new();
                visit_expr_textures(graph, *id, &mut seen, f);
            }
            _ => {}
        }
    }
    for inp in vec3_ports(surface) {
        match inp {
            Input::Texture(tb) => f(tb),
            Input::Expression(id) => {
                let mut seen = BTreeSet::new();
                visit_expr_textures(graph, *id, &mut seen, f);
            }
            _ => {}
        }
    }
}

fn visit_expr_textures(
    graph: &ExprGraph,
    id: ExprId,
    seen: &mut BTreeSet<ExprId>,
    f: &mut dyn FnMut(&TextureBinding),
) {
    if !seen.insert(id) {
        return;
    }
    let Some(node) = graph.get(id) else {
        return;
    };
    if let ExprNode::Texture(tex)
    | ExprNode::ImageTexture { tex, .. }
    | ExprNode::ImageBox { tex, .. } = node
    {
        f(tex);
    }
    for child in node.child_ids() {
        visit_expr_textures(graph, child, seen, f);
    }
}

fn scalar_ports(surface: &OpenPbrSurface) -> [&Input<f32>; 23] {
    [
        &surface.base_metalness,
        &surface.specular_roughness,
        &surface.specular_ior,
        &surface.specular_roughness_anisotropy,
        &surface.coat_weight,
        &surface.coat_roughness,
        &surface.coat_ior,
        &surface.coat_darkening,
        &surface.fuzz_weight,
        &surface.fuzz_roughness,
        &surface.thin_film_weight,
        &surface.thin_film_thickness,
        &surface.thin_film_ior,
        &surface.subsurface_weight,
        &surface.subsurface_radius,
        &surface.subsurface_scatter_anisotropy,
        &surface.transmission_weight,
        &surface.transmission_depth,
        &surface.emission_luminance,
        &surface.geometry_opacity,
        &surface.base_height,
        &surface.coat_height,
        &surface.ambient_occlusion,
    ]
}

fn vec3_ports(surface: &OpenPbrSurface) -> [&Input<[f32; 3]>; 11] {
    [
        &surface.base_color,
        &surface.specular_color,
        &surface.geometry_tangent,
        &surface.coat_color,
        &surface.fuzz_color,
        &surface.subsurface_color,
        &surface.subsurface_radius_scale,
        &surface.transmission_color,
        &surface.emission_color,
        &surface.geometry_normal,
        &surface.geometry_coat_normal,
    ]
}

type LoweredProjectMaterials = (
    Vec<CompiledMaterialEntry>,
    BTreeSet<String>,
    BTreeSet<String>,
    BTreeSet<String>,
    bool,
    usize,
);

fn lower_all_project_materials(
    project: &ProjectIr,
    clock: Option<&AssetInputIr>,
    diagnostics: &mut Vec<CompilerDiagnostic>,
) -> LoweredProjectMaterials {
    let mut materials = Vec::with_capacity(project.materials.len());
    let mut all_vtx_disp_params = BTreeSet::new();
    let mut all_frag_params = BTreeSet::new();
    let mut shader_attributes = BTreeSet::new();
    let mut needs_baked_ao = false;
    let mut total_baked_textures = 0usize;

    for mat in &project.materials {
        let entry = lower_and_classify_material(mat, project, clock, diagnostics);
        total_baked_textures += entry.baked_textures.len();
        if entry.uses_baked_ao {
            needs_baked_ao = true;
            shader_attributes.insert("_bbn_baked_ao".to_string());
        }
        if entry
            .expressions
            .nodes
            .iter()
            .any(|n| matches!(n, ExprNode::GeneratedPosition))
        {
            shader_attributes.insert(GENERATED_ATTRIBUTE.to_string());
        }
        all_vtx_disp_params.extend(entry.vertex_displacement_params.iter().cloned());
        all_frag_params.extend(entry.fragment_params.iter().cloned());
        collect_surface_attributes(&entry.surface, &entry.expressions, &mut shader_attributes);
        materials.push(entry);
    }
    (
        materials,
        all_vtx_disp_params,
        all_frag_params,
        shader_attributes,
        needs_baked_ao,
        total_baked_textures,
    )
}

fn classify_project_inputs(
    project: &ProjectIr,
    creation_params: &BTreeSet<String>,
    cpu_dynamic_params: &BTreeSet<String>,
    driver_params: &BTreeSet<String>,
    hoisted_vtx_params: &BTreeSet<String>,
    all_vtx_disp_params: &BTreeSet<String>,
    all_frag_params: &BTreeSet<String>,
) -> Vec<InputClassification> {
    let mut out = Vec::with_capacity(project.inputs.len());
    for inp in &project.inputs {
        let affects_cpu = creation_params.contains(&inp.name);
        let pure_hoisted_or_disp =
            hoisted_vtx_params.contains(&inp.name) || all_vtx_disp_params.contains(&inp.name);
        let affects_dyn_pose =
            cpu_dynamic_params.contains(&inp.name) || driver_params.contains(&inp.name);
        let affects_vtx = pure_hoisted_or_disp || affects_dyn_pose;
        let affects_frag = all_frag_params.contains(&inp.name);

        let primary_stage = if affects_cpu {
            ExecStage::CpuCreation
        } else if affects_dyn_pose {
            ExecStage::Simulation
        } else if pure_hoisted_or_disp {
            ExecStage::GpuVertex
        } else if affects_frag {
            ExecStage::GpuFragment
        } else if inp.is_custom_property() {
            ExecStage::Simulation
        } else {
            ExecStage::CompileTime
        };

        out.push(InputClassification {
            input: inp.clone(),
            primary_stage,
            affects_cpu_creation: affects_cpu,
            affects_dynamic_geometry: affects_dyn_pose,
            affects_gpu_vertex: affects_vtx,
            affects_gpu_fragment: affects_frag,
        });
    }
    out
}

/// Parameters and textures the vertex shader needs for material displacement.
fn displacement_dependencies(
    material: &str,
    height: &Input<f32>,
    space: DisplacementSpace,
    expressions: &ExprGraph,
    diagnostics: &mut Vec<CompilerDiagnostic>,
) -> ExprDependencies {
    let root = match (space, height) {
        (DisplacementSpace::Vector { offset }, _) => offset,
        (_, Input::Expression(id)) => *id,
        (_, Input::Texture(texture)) => {
            let mut deps = ExprDependencies::default();
            deps.textures.insert(texture.slot_name.clone());
            return deps;
        }
        _ => return ExprDependencies::default(),
    };
    let deps = expressions.dependencies(root);
    if deps.uses_fragment_normal {
        diagnostics.push(CompilerDiagnostic {
            severity: bevy_blender_nodes_ir::DiagnosticSeverity::Error,
            tree: material.to_owned(),
            node: "Displacement".into(),
            bl_idname: "ShaderNodeOutputMaterial".into(),
            message: "vertex displacement depends on a fragment Bump or Normal Map output".into(),
        });
    }
    deps
}

fn collect_surface_fragment_params(
    surface: &OpenPbrSurface,
    graph: &ExprGraph,
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for inp in scalar_ports(surface) {
        if !std::ptr::eq(inp, &raw const surface.base_height)
            && let Input::Expression(id) = inp
        {
            out.extend(graph.dependencies(*id).params);
        }
    }
    for inp in vec3_ports(surface) {
        if let Input::Expression(id) = inp {
            out.extend(graph.dependencies(*id).params);
        }
    }
    out
}

fn collect_surface_attributes(
    surface: &OpenPbrSurface,
    graph: &ExprGraph,
    out: &mut BTreeSet<String>,
) {
    for inp in scalar_ports(surface) {
        match inp {
            Input::Attribute(a) => {
                out.insert(a.name.clone());
            }
            Input::Expression(id) => {
                out.extend(graph.dependencies(*id).attributes);
            }
            _ => {}
        }
    }
    for inp in vec3_ports(surface) {
        match inp {
            Input::Attribute(a) => {
                out.insert(a.name.clone());
            }
            Input::Expression(id) => {
                out.extend(graph.dependencies(*id).attributes);
            }
            _ => {}
        }
    }
}

fn collect_alpha_attributes(materials: &[CompiledMaterialEntry]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for material in materials {
        let nodes = material
            .expressions
            .nodes
            .iter()
            .filter_map(|node| match node {
                ExprNode::Attribute(binding) => Some(binding),
                _ => None,
            });
        let scalars = scalar_ports(&material.surface)
            .into_iter()
            .filter_map(|port| match port {
                Input::Attribute(binding) => Some(binding),
                _ => None,
            });
        let vectors = vec3_ports(&material.surface)
            .into_iter()
            .filter_map(|port| match port {
                Input::Attribute(binding) => Some(binding),
                _ => None,
            });
        out.extend(
            nodes
                .chain(scalars)
                .chain(vectors)
                .filter(|binding| binding.component == Some(3))
                .map(|binding| binding.name.clone()),
        );
    }
    out
}

fn collect_object_and_morph_drivers(project: &ProjectIr) -> (BTreeSet<String>, Vec<String>) {
    let mut params = BTreeSet::new();
    let mut morph_names = BTreeSet::new();

    for drv in &project.root_drivers {
        params.extend(drv.expr.referenced_params(&drv.variables));
    }
    for col in project.collections.values() {
        for entry in &col.entries {
            for part in &entry.parts {
                for drv in &part.transform_drivers {
                    params.extend(drv.expr.referenced_params(&drv.variables));
                }
                for sk in &part.shape_key_drivers {
                    params.extend(sk.expr.referenced_params(&sk.variables));
                    morph_names.insert(sk.shape_key_name.clone());
                }
            }
        }
    }

    (params, morph_names.into_iter().collect())
}

#[allow(clippy::too_many_arguments)]
fn build_gpu_shader_layout(
    project: &ProjectIr,
    hoisted_vtx_params: &BTreeSet<String>,
    vtx_disp_params: &BTreeSet<String>,
    frag_params: &BTreeSet<String>,
    morph_targets: Vec<String>,
    shader_attributes: BTreeSet<String>,
    needs_baked_ao: bool,
    materials: &[CompiledMaterialEntry],
) -> GpuShaderLayout {
    let mut param_set = BTreeSet::new();
    param_set.extend(hoisted_vtx_params.iter().cloned());
    param_set.extend(vtx_disp_params.iter().cloned());
    param_set.extend(frag_params.iter().cloned());

    let defaults = default_param_map(project);
    let uniform_params: Vec<(String, f32)> = param_set
        .into_iter()
        .map(|name| {
            let def = defaults.get(&name).copied().unwrap_or(0.0);
            (name, def)
        })
        .collect();

    let mut extra_tex_set = BTreeSet::new();
    for m in materials {
        for slot in &m.tex_bindings.extra_slots {
            extra_tex_set.insert(slot.key.clone());
        }
    }

    GpuShaderLayout {
        uniform_params,
        morph_targets,
        custom_attributes: shader_attributes.into_iter().collect(),
        alpha_attributes: collect_alpha_attributes(materials),
        extra_texture_keys: extra_tex_set.into_iter().collect(),
        needs_baked_ao_attribute: needs_baked_ao,
    }
}
