//! Dynamic GPU uniform layout, `<Asset>MaterialExt` Rust struct emission, and shared
//! [`GenericWeslResolver`] implementing [`WeslBindingResolver`] for both vertex and fragment WESL.

use crate::analysis::{CompiledAssetBundle, CompiledMaterialEntry, GpuShaderLayout};
use openpbr_core::{
    AttributeBinding, TextureBinding, TextureEncoding, TextureSwizzle, WrapMode,
    expr::{GENERATED_ATTRIBUTE, GeometryInput},
    wesl::WeslBindingResolver,
};
use std::fmt::Write;

/// Asset-agnostic [`WeslBindingResolver`] mapping parameters to `ext_uniforms.params_{k}.{xyzw}`,
/// mesh attributes to `@location(11..)` varyings (or `@location(8..)` vertex inputs), and 2D
/// textures to `StandardMaterial` samples or `@binding(101 + 2*t)` auxiliary textures.
pub struct GenericWeslResolver<'a> {
    /// Asset-wide GPU resource layout.
    pub layout: &'a GpuShaderLayout,
    /// Optional material entry (provides `std_base_color`, `std_orm`, `std_normal_map` shortcuts in fragment stage).
    pub material: Option<&'a CompiledMaterialEntry>,
    /// `true` when emitting `@vertex` WGSL (`textureSampleLevel`); `false` for `@fragment` (`textureSample`).
    pub is_vertex_stage: bool,
}

impl WeslBindingResolver for GenericWeslResolver<'_> {
    fn resolve_param(&self, name: &str, default_value: f32) -> String {
        if let Some((vec_idx, ch)) = self.layout.find_param_slot(name) {
            format!("ext_uniforms.params_{vec_idx}.{ch}")
        } else {
            format!("{default_value:?}")
        }
    }

    fn resolve_attribute(&self, attr: &AttributeBinding) -> String {
        let slot = self
            .layout
            .custom_attributes
            .iter()
            .position(|a| a == &attr.name);
        let has_alpha = self.layout.alpha_attributes.contains(&attr.name);
        let (rgb, alpha) = match slot {
            None => ("vec3<f32>(0.0)".to_string(), None),
            Some(slot) if self.is_vertex_stage => {
                let input = format!("v.custom_attr_{slot}");
                if has_alpha {
                    (format!("{input}.xyz"), Some(format!("{input}.w")))
                } else {
                    (input, None)
                }
            }
            Some(slot) => (
                format!("bbn_attr_{slot}.xyz"),
                has_alpha.then(|| format!("bbn_attr_{slot}.w")),
            ),
        };
        match attr.component {
            None => rgb,
            Some(0) => format!("vec3<f32>({rgb}.x)"),
            Some(1) => format!("vec3<f32>({rgb}.y)"),
            Some(2) => format!("vec3<f32>({rgb}.z)"),
            Some(_) => format!("vec3<f32>({})", alpha.unwrap_or_else(|| "1.0".to_string())),
        }
    }

    fn resolve_texture_vec3(&self, tex: &TextureBinding) -> String {
        if !self.is_vertex_stage
            && let Some(mat) = self.material
        {
            if mat
                .tex_bindings
                .std_normal_map
                .as_ref()
                .is_some_and(|s| s.key == tex.slot_name)
                && self
                    .layout
                    .find_extra_texture_index(&tex.slot_name)
                    .is_none()
            {
                // Bevy's `pbr_input_from_standard_material` already perturbed `pbr_input.N`
                // with `StandardMaterial::normal_map_texture`, so tangent identity `(0, 0, 1)` avoids double application.
                return "vec3<f32>(0.0, 0.0, 1.0)".to_string();
            }
            if mat
                .tex_bindings
                .std_base_color
                .as_ref()
                .is_some_and(|s| s.key == tex.slot_name)
                && self
                    .layout
                    .find_extra_texture_index(&tex.slot_name)
                    .is_none()
            {
                return "base_albedo_sample".to_string();
            }
            if mat
                .tex_bindings
                .std_orm
                .as_ref()
                .is_some_and(|s| s.key == tex.slot_name)
                && self
                    .layout
                    .find_extra_texture_index(&tex.slot_name)
                    .is_none()
            {
                return "base_orm_sample".to_string();
            }
        }

        let Some(tex_idx) = self.layout.find_extra_texture_index(&tex.slot_name) else {
            return if tex.encoding == TextureEncoding::TangentNormal {
                "vec3<f32>(0.0, 0.0, 1.0)".to_string()
            } else {
                "vec3<f32>(1.0)".to_string()
            };
        };

        let sample_rgba = self.sample_extra_rgba(tex_idx, tex);
        if tex.encoding == TextureEncoding::TangentNormal {
            format!("openpbr_unit_or_z(({sample_rgba}).xyz * 2.0 - vec3<f32>(1.0))")
        } else {
            format!("({sample_rgba}).xyz")
        }
    }

    fn standard_normal_applied(&self, tex: &TextureBinding) -> bool {
        self.material.is_some_and(|m| {
            m.tex_bindings
                .std_normal_map
                .as_ref()
                .is_some_and(|s| s.key == tex.slot_name)
        })
    }

    fn resolve_texture_scalar(&self, tex: &TextureBinding) -> String {
        let ch = match tex.swizzle {
            TextureSwizzle::Rgb | TextureSwizzle::R => "x",
            TextureSwizzle::G => "y",
            TextureSwizzle::B => "z",
            TextureSwizzle::A => "w",
        };

        if !self.is_vertex_stage
            && let Some(mat) = self.material
            && self
                .layout
                .find_extra_texture_index(&tex.slot_name)
                .is_none()
        {
            if mat
                .tex_bindings
                .std_orm
                .as_ref()
                .is_some_and(|s| s.key == tex.slot_name)
            {
                return match tex.swizzle {
                    TextureSwizzle::Rgb | TextureSwizzle::R => "base_orm_sample.x".to_string(),
                    TextureSwizzle::G => "base_orm_sample.y".to_string(),
                    TextureSwizzle::B => "base_orm_sample.z".to_string(),
                    TextureSwizzle::A => "1.0".to_string(),
                };
            }
            if mat
                .tex_bindings
                .std_base_color
                .as_ref()
                .is_some_and(|s| s.key == tex.slot_name)
            {
                return if tex.swizzle == TextureSwizzle::A {
                    "base_alpha_sample".to_string()
                } else {
                    format!("base_albedo_sample.{ch}")
                };
            }
        }

        let Some(tex_idx) = self.layout.find_extra_texture_index(&tex.slot_name) else {
            return "1.0".to_string();
        };
        let sample_rgba = self.sample_extra_rgba(tex_idx, tex);
        format!("({sample_rgba}).{ch}")
    }

    fn resolve_texture_at(&self, tex: &TextureBinding, uv: &str, closest: bool) -> String {
        let Some(tex_idx) = self.layout.find_extra_texture_index(&tex.slot_name) else {
            return "vec4<f32>(1.0)".to_string();
        };
        // Bevy images are top-down, Blender UVs bottom-up.
        let top_down = format!("vec2<f32>(({uv}).x, 1.0 - ({uv}).y)");
        let sample = if closest {
            let mode = match tex.wrap {
                WrapMode::Periodic => 0,
                WrapMode::Clamp => 1,
                WrapMode::Mirror => 2,
            };
            format!("openpbr_texel_closest(extra_tex_{tex_idx}, {top_down}, {mode}u)")
        } else if self.is_vertex_stage {
            format!(
                "textureSampleLevel(extra_tex_{tex_idx}, extra_sampler_{tex_idx}, {top_down}, 0.0)"
            )
        } else {
            format!("textureSample(extra_tex_{tex_idx}, extra_sampler_{tex_idx}, {top_down})")
        };
        // The GPU decodes sRGB texels itself.
        if tex.encoding == TextureEncoding::TangentNormal {
            format!("openpbr_tangent_rgba({sample})")
        } else {
            sample
        }
    }

    fn resolve_geometry(&self, input: GeometryInput) -> String {
        if self.is_vertex_stage {
            match input {
                GeometryInput::Uv0 => "vec3<f32>(v_uv0.x, 1.0 - v_uv0.y, 0.0)".to_string(),
                GeometryInput::ObjectPosition => "rest_zup".to_string(),
                GeometryInput::WorldPosition => {
                    "vec3<f32>(world_pos.x, -world_pos.z, world_pos.y)".to_string()
                }
                GeometryInput::WorldNormal => {
                    "vec3<f32>(world_n.x, -world_n.z, world_n.y)".to_string()
                }
                GeometryInput::UpComponent => "vec3<f32>(world_n.y)".to_string(),
                GeometryInput::Backfacing => "vec3<f32>(0.0)".to_string(),
                GeometryInput::BakedAmbientOcclusion => self.resolve_baked_ao_wgsl(),
                GeometryInput::WorldTangent => "bbn_world_tangent".to_string(),
                GeometryInput::ObjectRandom => object_random_wgsl("model"),
            }
        } else {
            match input {
                GeometryInput::Uv0 => "vec3<f32>(frag_uv0.x, 1.0 - frag_uv0.y, 0.0)".to_string(),
                GeometryInput::ObjectPosition => "bbn_rest_zup.xyz".to_string(),
                GeometryInput::WorldPosition => {
                    "vec3<f32>(in.world_position.x, -in.world_position.z, in.world_position.y)"
                        .to_string()
                }
                GeometryInput::WorldNormal => {
                    "normalize(vec3<f32>(pbr_in.world_normal.x, -pbr_in.world_normal.z, pbr_in.world_normal.y))".to_string()
                }
                GeometryInput::UpComponent => "vec3<f32>(pbr_input.N.y)".to_string(),
                GeometryInput::Backfacing => "vec3<f32>(select(1.0, 0.0, is_front))".to_string(),
                GeometryInput::BakedAmbientOcclusion => self.resolve_baked_ao_wgsl(),
                GeometryInput::WorldTangent => "bbn_world_tangent".to_string(),
                GeometryInput::ObjectRandom => object_random_wgsl("bbn_model"),
            }
        }
    }

    fn resolve_generated(&self) -> String {
        let Some(slot) = self
            .layout
            .custom_attributes
            .iter()
            .position(|a| a == GENERATED_ATTRIBUTE)
        else {
            return self.resolve_geometry(GeometryInput::ObjectPosition);
        };
        if self.is_vertex_stage {
            format!("v.custom_attr_{slot}")
        } else {
            format!("bbn_attr_{slot}.xyz")
        }
    }

    fn resolve_object_matrix(&self) -> String {
        if self.is_vertex_stage {
            "model".to_string()
        } else {
            "bbn_model".to_string()
        }
    }

    fn resolve_view_matrix(&self) -> String {
        "view.view_from_world".to_string()
    }

    fn resolve_ndotv(&self) -> String {
        if self.is_vertex_stage {
            "1.0".to_string()
        } else {
            "clamp(dot(pbr_input.N, pbr_input.V), 0.0, 1.0)".to_string()
        }
    }
}

/// Bevy has no per-object random id, so hash the object's position.
fn object_random_wgsl(model: &str) -> String {
    format!(
        "vec3<f32>(openpbr_pcg3d_unit(bitcast<i32>({model}[3].x), bitcast<i32>({model}[3].y), bitcast<i32>({model}[3].z)).x)"
    )
}

impl GenericWeslResolver<'_> {
    fn resolve_baked_ao_wgsl(&self) -> String {
        if let Some(slot) = self
            .layout
            .custom_attributes
            .iter()
            .position(|a| a == "_bbn_baked_ao")
        {
            if self.is_vertex_stage {
                format!("vec3<f32>(clamp(v.custom_attr_{slot}.x, 0.0, 1.0))")
            } else {
                format!("vec3<f32>(clamp(bbn_attr_{slot}.x, 0.0, 1.0))")
            }
        } else {
            "vec3<f32>(1.0)".to_string()
        }
    }

    fn sample_extra_rgba(&self, tex_idx: usize, tex: &TextureBinding) -> String {
        let base_uv = if self.is_vertex_stage {
            "v_uv0"
        } else {
            "frag_uv0"
        };
        // Note: `base_uv` is in Bevy top-down UV convention `(u, 1 - v_bl)`.
        // Applying Blender UV scale/offset `(u * su + ou, 1.0 - ((1.0 - v_bevy) * sv + ov))`:
        let uv_expr = if (tex.uv_scale[0] - 1.0).abs() < 1e-5
            && (tex.uv_scale[1] - 1.0).abs() < 1e-5
            && tex.uv_offset[0].abs() < 1e-5
            && tex.uv_offset[1].abs() < 1e-5
        {
            base_uv.to_string()
        } else {
            format!(
                "vec2<f32>({base_uv}.x * {:?} + {:?}, 1.0 - ((1.0 - {base_uv}.y) * {:?} + {:?}))",
                tex.uv_scale[0], tex.uv_offset[0], tex.uv_scale[1], tex.uv_offset[1]
            )
        };

        if self.is_vertex_stage {
            format!(
                "textureSampleLevel(extra_tex_{tex_idx}, extra_sampler_{tex_idx}, {uv_expr}, 0.0)"
            )
        } else {
            format!("textureSample(extra_tex_{tex_idx}, extra_sampler_{tex_idx}, {uv_expr})")
        }
    }
}

/// Emits the WGSL `struct <Pascal>ShaderUniforms` + `@binding(100..)` uniform and texture bindings
/// shared identically by `vertex.wesl` and `fragment.wesl`.
pub fn emit_wesl_uniform_and_texture_decls(pascal: &str, layout: &GpuShaderLayout) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "struct {pascal}ShaderUniforms {{");
    let _ = writeln!(out, "    material_info: vec4<f32>,");
    let _ = writeln!(out, "    morph_weights: vec4<f32>,");
    for i in 0..layout.param_vec4_count() {
        let _ = writeln!(out, "    params_{i}: vec4<f32>,");
    }
    let _ = writeln!(out, "}}");
    let _ = writeln!(
        out,
        "@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> ext_uniforms: {pascal}ShaderUniforms;"
    );
    for i in 0..layout.extra_texture_keys.len() {
        let tex_b = 101 + 2 * i;
        let smp_b = 102 + 2 * i;
        let _ = writeln!(
            out,
            "@group(constants::MATERIAL_BIND_GROUP) @binding({tex_b}) var extra_tex_{i}: texture_2d<f32>;"
        );
        let _ = writeln!(
            out,
            "@group(constants::MATERIAL_BIND_GROUP) @binding({smp_b}) var extra_sampler_{i}: sampler;"
        );
    }
    out
}

/// Emits the Rust source definitions for `<Pascal>ShaderUniforms`, `<Pascal>MaterialExt`,
/// `EXTRA_VERTEX_ATTRIBUTES`, and `MORPH_TARGET_NAMES`.
pub fn emit_rust_material_ext_defs(
    bundle: &CompiledAssetBundle,
    pascal: &str,
    vtx_uuid: &str,
    frag_uuid: &str,
) -> String {
    let layout = &bundle.gpu_layout;
    let uniform_struct = format!("{pascal}ShaderUniforms");
    let ext_struct = format!("{pascal}MaterialExt");

    let mut uniform_fields = String::new();
    for i in 0..layout.param_vec4_count() {
        let names = layout
            .uniform_params
            .iter()
            .skip(4 * i)
            .take(4)
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let doc = format!("Packed shader inputs in component order: {names}.");
        let _ = writeln!(
            uniform_fields,
            "    #[doc = {doc:?}]\n    pub params_{i}: bevy_math::Vec4,"
        );
    }

    let mut ext_tex_fields = String::new();
    for i in 0..layout.extra_texture_keys.len() {
        let tex_b = 101 + 2 * i;
        let smp_b = 102 + 2 * i;
        let _ = writeln!(
            ext_tex_fields,
            "    /// Additional authored texture bound to this shader sampler.\n    #[texture({tex_b})]\n    #[sampler({smp_b})]\n    pub extra_tex_{i}: Option<Handle<Image>>,"
        );
    }

    let attr_specs = emit_extra_vertex_attr_specs(&bundle.project.asset_name, pascal, layout);
    let morph_list: Vec<String> = layout
        .morph_targets
        .iter()
        .map(|s| format!("{s:?}"))
        .collect();
    let morph_slice_lit = morph_list.join(", ");

    format!(
        r#"/// Stable handle for the generated vertex shader.
pub const VERTEX_SHADER_HANDLE: Handle<Shader> = bevy::asset::uuid_handle!("{vtx_uuid}");
/// Stable handle for the generated fragment shader.
pub const FRAGMENT_SHADER_HANDLE: Handle<Shader> = bevy::asset::uuid_handle!("{frag_uuid}");

/// Vertex attributes read by the asset shaders.
pub const EXTRA_VERTEX_ATTRIBUTES: &[ExtraVertexAttrSpec] = &[
{attr_specs}];

/// Shape key names in shader weight order.
pub const MORPH_TARGET_NAMES: &[&str] = &[{morph_slice_lit}];

/// Per-material values and deformation controls uploaded to the shader.
#[derive(Clone, Copy, Debug, Default, PartialEq, Reflect, bevy::render::render_resource::ShaderType)]
pub struct {uniform_struct} {{
    /// The first component selects the authored material.
    pub material_info: bevy_math::Vec4,
    /// Shape key weights in the order of `MORPH_TARGET_NAMES`.
    pub morph_weights: bevy_math::Vec4,
{uniform_fields}}}

/// Extends Bevy standard PBR with the compiled surface expressions.
#[derive(Asset, bevy::render::render_resource::AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct {ext_struct} {{
    /// Material parameters shared by the vertex and fragment shaders.
    #[uniform(100)]
    pub uniforms: {uniform_struct},
{ext_tex_fields}}}

impl bevy::pbr::MaterialExtension for {ext_struct} {{
    fn vertex_shader() -> bevy::shader::ShaderRef {{
        VERTEX_SHADER_HANDLE.into()
    }}

    fn prepass_vertex_shader() -> bevy::shader::ShaderRef {{
        VERTEX_SHADER_HANDLE.into()
    }}

    fn fragment_shader() -> bevy::shader::ShaderRef {{
        FRAGMENT_SHADER_HANDLE.into()
    }}

    fn enable_prepass() -> bool {{
        false
    }}

    fn specialize(
        pipeline: &bevy::pbr::MaterialExtensionPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        key: bevy::pbr::MaterialExtensionKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {{
        bevy_blender_nodes::specialize_extra_vertex_attributes(
            pipeline,
            descriptor,
            layout,
            key,
            EXTRA_VERTEX_ATTRIBUTES,
        )
    }}
}}
"#
    )
}

fn emit_extra_vertex_attr_specs(
    asset_name: &str,
    pascal: &str,
    layout: &GpuShaderLayout,
) -> String {
    let mut attr_specs = String::new();
    let mut loc = 8u32;
    let asset_hash = fnv1a_u32(asset_name);
    for (i, mname) in layout.morph_targets.iter().enumerate() {
        let attr_id = 0x6e0b_0000_0000_0000_u64 | (u64::from(asset_hash) << 16) | u64::from(loc);
        let label = format!("{pascal}_Morph_{i}");
        let _ = writeln!(
            attr_specs,
            "    ExtraVertexAttrSpec {{
        attribute: ExtraVertexAttrSpec::make_attribute({label:?}, {attr_id:#x}, AttributeFormatIr::Float32x3),
        shader_location: {loc},
        format: AttributeFormatIr::Float32x3,
        source: VertexAttrSource::MorphTarget({mname:?}),
        convert_zup_vector: true,
    }},"
        );
        loc += 1;
    }
    for (i, aname) in layout.custom_attributes.iter().enumerate() {
        let attr_id = 0x6e0b_0000_0000_0000_u64 | (u64::from(asset_hash) << 16) | u64::from(loc);
        let label = format!("{pascal}_Attr_{i}");
        let format = if layout.alpha_attributes.contains(aname) {
            "AttributeFormatIr::Float32x4"
        } else {
            "AttributeFormatIr::Float32x3"
        };
        let _ = writeln!(
            attr_specs,
            "    ExtraVertexAttrSpec {{
        attribute: ExtraVertexAttrSpec::make_attribute({label:?}, {attr_id:#x}, {format}),
        shader_location: {loc},
        format: {format},
        source: VertexAttrSource::CustomAttribute({aname:?}),
        convert_zup_vector: false,
    }},"
        );
        loc += 1;
    }
    attr_specs
}

/// Emits the body of `CompiledNodeAsset::build_material_ext`.
pub fn emit_build_material_ext_body(bundle: &CompiledAssetBundle, pascal: &str) -> String {
    let layout = &bundle.gpu_layout;
    let uniform_struct = format!("{pascal}ShaderUniforms");
    let ext_struct = format!("{pascal}MaterialExt");

    let mut out = String::new();
    let _ = writeln!(
        out,
        "let param_val = |name: &str| -> f32 {{ self.lookup_param(dynamic, name) }};"
    );

    let mut vec4_inits = String::new();
    for v_idx in 0..layout.param_vec4_count() {
        let mut comps = [
            "0.0_f32".to_string(),
            "0.0_f32".to_string(),
            "0.0_f32".to_string(),
            "0.0_f32".to_string(),
        ];
        for (c, comp) in comps.iter_mut().enumerate() {
            if let Some((pname, _)) = layout.uniform_params.get(v_idx * 4 + c) {
                *comp = format!("param_val({pname:?})");
            }
        }
        let _ = writeln!(
            vec4_inits,
            "                params_{v_idx}: bevy_math::Vec4::new({}, {}, {}, {}),",
            comps[0], comps[1], comps[2], comps[3]
        );
    }

    let mut tex_inits = String::new();
    for (i, key) in layout.extra_texture_keys.iter().enumerate() {
        let _ = writeln!(
            tex_inits,
            "            extra_tex_{i}: extra_textures.get({key:?}).cloned(),"
        );
    }

    let _ = writeln!(
        out,
        "        {ext_struct} {{
            uniforms: {uniform_struct} {{
                material_info: bevy_math::Vec4::new(material_index as f32, 0.0, 0.0, 0.0),
                morph_weights: bevy_math::Vec4::from_array(morph_weights),
{vec4_inits}            }},
{tex_inits}        }}"
    );
    out
}

/// Deterministic 32-bit FNV-1a hash used for collision-free shader UUIDs and vertex attribute IDs.
pub fn fnv1a_u32(s: &str) -> u32 {
    let mut h = 0x811c_9dc5_u32;
    for &b in s.as_bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}
