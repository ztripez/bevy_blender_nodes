#![doc = include_str!("../README.md")]

pub mod blackbody;
pub mod curve;
pub mod cycles;
pub mod expr;
pub mod images;
pub mod layers;
pub mod materialx;
pub mod math;
pub mod patterns;
pub(crate) mod procedural;
pub mod textures;
pub mod wesl;

use bevy_math::{Vec2, Vec3};
use expr::ExprId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Texture wrap addressing mode, matching MaterialX, Blender, and Substansiate conventions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum WrapMode {
    /// Tile texture coordinates outside `[0, 1]` (`REPEAT`).
    #[default]
    Periodic,
    /// Clamp texture coordinates to `[0, 1]` (`EXTEND` / `CLAMP`).
    Clamp,
    /// Mirror texture coordinates across integer boundaries.
    Mirror,
}

/// Texture transfer encoding applied before shader evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum TextureEncoding {
    /// Linear data (`Non-Color` masks, roughness, metallic, height, or linear HDR).
    #[default]
    Linear,
    /// IEC 61966-2-1 sRGB color texture converted to linear Rec.709 on sample.
    Srgb,
    /// Tangent-space normal map unpacked from `[0, 1]` to unit `[-1, 1]` direction.
    TangentNormal,
}

/// Channel selector when reading a scalar or RGB vector from a 2D texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum TextureSwizzle {
    /// Full three-channel RGB vector.
    #[default]
    Rgb,
    /// Red channel (`x`).
    R,
    /// Green channel (`y`).
    G,
    /// Blue channel (`z`).
    B,
    /// Alpha channel (`w`).
    A,
}

/// Binding to a 2D texture slot referenced by an [`OpenPbrSurface`] or [`expr::ExprGraph`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextureBinding {
    /// Logical texture slot identifier within the material.
    pub slot_name: String,
    /// Optional relative file path inside an extracted asset pack.
    pub relative_path: Option<String>,
    /// Transfer encoding of the stored texels.
    pub encoding: TextureEncoding,
    /// UV wrap mode along U and V.
    pub wrap: WrapMode,
    /// Channel swizzle read by this binding.
    pub swizzle: TextureSwizzle,
    /// UV tiling multiplier `[su, sv]`.
    pub uv_scale: [f32; 2],
    /// UV translation offset `[ou, ov]`.
    pub uv_offset: [f32; 2],
}

impl TextureBinding {
    /// Creates a repeating sRGB color texture binding for `slot_name`.
    pub fn srgb_color(slot_name: impl Into<String>) -> Self {
        Self {
            slot_name: slot_name.into(),
            relative_path: None,
            encoding: TextureEncoding::Srgb,
            wrap: WrapMode::Periodic,
            swizzle: TextureSwizzle::Rgb,
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
        }
    }

    /// Creates a repeating linear data texture binding reading `swizzle` from `slot_name`.
    pub fn linear_channel(slot_name: impl Into<String>, swizzle: TextureSwizzle) -> Self {
        Self {
            slot_name: slot_name.into(),
            relative_path: None,
            encoding: TextureEncoding::Linear,
            wrap: WrapMode::Periodic,
            swizzle,
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
        }
    }

    /// Creates a repeating tangent-space normal map binding for `slot_name`.
    pub fn tangent_normal(slot_name: impl Into<String>) -> Self {
        Self {
            slot_name: slot_name.into(),
            relative_path: None,
            encoding: TextureEncoding::TangentNormal,
            wrap: WrapMode::Periodic,
            swizzle: TextureSwizzle::Rgb,
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
        }
    }
}

/// Binding to a named mesh or instance vertex attribute (e.g. `"Col"`, `"crevice"`, `"wear"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AttributeBinding {
    /// Mesh or instance attribute name as authored in Blender or Bevy.
    pub name: String,
    /// Optional component index (`0 = x`, `1 = y`, `2 = z`, `3 = w`) when reading a single channel.
    pub component: Option<u8>,
}

impl AttributeBinding {
    /// Binds a three-component vector attribute by `name`.
    pub fn vec3(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            component: None,
        }
    }

    /// Binds a single scalar `component` (`0..=3`) of `name`.
    pub fn channel(name: impl Into<String>, component: u8) -> Self {
        Self {
            name: name.into(),
            component: Some(component),
        }
    }
}

/// Generalized OpenPBR port source: constant literal, 2D texture map, vertex/instance attribute,
/// or procedural shader expression in an [`expr::ExprGraph`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Input<T> {
    /// Compile-time constant value.
    Constant(T),
    /// Sample from a 2D texture slot.
    Texture(TextureBinding),
    /// Read from a mesh or instance attribute.
    Attribute(AttributeBinding),
    /// Evaluate a procedural node inside the material's [`expr::ExprGraph`].
    Expression(ExprId),
}

impl<T: Copy> Input<T> {
    /// Wraps a constant value in [`Input::Constant`].
    pub const fn constant(value: T) -> Self {
        Self::Constant(value)
    }

    /// Returns `Some(value)` when this input is an [`Input::Constant`].
    pub const fn as_constant(&self) -> Option<T> {
        match self {
            Self::Constant(v) => Some(*v),
            _ => None,
        }
    }

    /// Returns `true` when this input requires runtime attribute or expression evaluation.
    pub const fn is_procedural(&self) -> bool {
        matches!(self, Self::Expression(_) | Self::Attribute(_))
    }
}

/// Coordinate system of an authored material normal.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NormalSpace {
    /// Surface UV tangent frame, with +Z along the mesh normal.
    #[default]
    Tangent,
    /// Blender world axes (+Z up), used by Blender shader vector outputs.
    BlenderWorld,
}

/// All 32 named OpenPBR `1.1.2` surface inputs in the shared `Substansiate` / `bevy_blender_nodes`
/// profile, plus signed `base_height` and `coat_height` displacement utilities.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenPbrSurface {
    /// Human-readable surface or material name.
    pub name: String,
    /// Base diffuse/metallic reflectance color in linear Rec.709 `[0, 1]^3`.
    pub base_color: Input<[f32; 3]>,
    /// Conductor blend weight `[0, 1]`.
    pub base_metalness: Input<f32>,
    /// Microfacet perceptual roughness `[0, 1]`.
    pub specular_roughness: Input<f32>,
    /// Dielectric index of refraction (default `1.5`).
    pub specular_ior: Input<f32>,
    /// Tint of the dielectric reflection at normal incidence (default white).
    #[serde(default = "white")]
    pub specular_color: Input<[f32; 3]>,
    /// Anisotropy ratio `[0, 1]` stretching specular highlights along [`Self::geometry_tangent`].
    pub specular_roughness_anisotropy: Input<f32>,
    /// Tangent direction for anisotropic specular reflection.
    pub geometry_tangent: Input<[f32; 3]>,
    /// Clearcoat layer coverage `[0, 1]`.
    pub coat_weight: Input<f32>,
    /// Transmittance tint of the dielectric coat `[0, 1]^3`.
    pub coat_color: Input<[f32; 3]>,
    /// Perceptual roughness of the coat interface `[0, 1]`.
    pub coat_roughness: Input<f32>,
    /// Index of refraction of the coat layer (default `1.6`).
    pub coat_ior: Input<f32>,
    /// Physical internal-reflection darkening factor under the coat `[0, 1]`.
    pub coat_darkening: Input<f32>,
    /// Grazing-angle microfiber fuzz/sheen weight `[0, 1]`.
    pub fuzz_weight: Input<f32>,
    /// Tint color of the fuzz lobe `[0, 1]^3`.
    pub fuzz_color: Input<[f32; 3]>,
    /// Microfiber roughness of the fuzz lobe `[0, 1]`.
    pub fuzz_roughness: Input<f32>,
    /// Iridescent thin-film interference weight `[0, 1]`.
    pub thin_film_weight: Input<f32>,
    /// Thin-film optical thickness in **micrometers** (`µm`) per OpenPBR `1.1.2`.
    pub thin_film_thickness: Input<f32>,
    /// Index of refraction of the thin film (default `1.4`).
    pub thin_film_ior: Input<f32>,
    /// Subsurface scattering blend weight `[0, 1]`.
    pub subsurface_weight: Input<f32>,
    /// Subsurface multiple-scattering albedo `[0, 1]^3`.
    pub subsurface_color: Input<[f32; 3]>,
    /// Subsurface mean-free-path scale in **meters**.
    pub subsurface_radius: Input<f32>,
    /// Per-channel RGB multiplier on [`Self::subsurface_radius`].
    pub subsurface_radius_scale: Input<[f32; 3]>,
    /// Henyey-Greenstein phase anisotropy `[-1, 1]`.
    pub subsurface_scatter_anisotropy: Input<f32>,
    /// Dielectric specular transmission weight `[0, 1]`.
    pub transmission_weight: Input<f32>,
    /// Beer-Lambert interior transmittance color at [`Self::transmission_depth`].
    pub transmission_color: Input<[f32; 3]>,
    /// Reference absorption distance in **meters** (`0.0` disables volume attenuation).
    pub transmission_depth: Input<f32>,
    /// Treat the surface as a thin two-sided sheet without interior refraction offset.
    pub geometry_thin_walled: Input<bool>,
    /// Emissive luminance in nits (`cd/m^2`).
    pub emission_luminance: Input<f32>,
    /// Linear RGB emission tint.
    pub emission_color: Input<[f32; 3]>,
    /// Surface coverage opacity `[0, 1]`.
    pub geometry_opacity: Input<f32>,
    /// Tangent-space substrate shading normal (default `[0, 0, 1]`).
    pub geometry_normal: Input<[f32; 3]>,
    /// Coordinate system of [`Self::geometry_normal`].
    #[serde(default)]
    pub geometry_normal_space: NormalSpace,
    /// Tangent-space clearcoat shading normal (default `[0, 0, 1]`).
    pub geometry_coat_normal: Input<[f32; 3]>,
    /// Coordinate system of [`Self::geometry_coat_normal`].
    #[serde(default)]
    pub geometry_coat_normal_space: NormalSpace,
    /// Signed vertex displacement along the geometric normal in **meters**.
    pub base_height: Input<f32>,
    /// Signed coat micro-relief height field used for screen-space bump perturbation.
    pub coat_height: Input<f32>,
    /// Diffuse ambient occlusion multiplier `[0, 1]` (`1.0` = unoccluded).
    pub ambient_occlusion: Input<f32>,
    /// Optional alpha-test cutoff threshold when using masked transparency.
    pub alpha_cutout: Option<f32>,
    /// Render both front and back faces without backface culling.
    pub double_sided: bool,
}

const fn white() -> Input<[f32; 3]> {
    Input::Constant([1.0, 1.0, 1.0])
}

impl Default for OpenPbrSurface {
    fn default() -> Self {
        Self::new("OpenPBRSurface")
    }
}

impl OpenPbrSurface {
    /// Creates an OpenPBR `1.1.2` surface initialized to standard OpenPBR specification defaults.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            base_color: Input::Constant([0.8, 0.8, 0.8]),
            base_metalness: Input::Constant(0.0),
            specular_roughness: Input::Constant(0.3),
            specular_ior: Input::Constant(1.5),
            specular_color: Input::Constant([1.0, 1.0, 1.0]),
            specular_roughness_anisotropy: Input::Constant(0.0),
            geometry_tangent: Input::Constant([1.0, 0.0, 0.0]),
            coat_weight: Input::Constant(0.0),
            coat_color: Input::Constant([1.0, 1.0, 1.0]),
            coat_roughness: Input::Constant(0.0),
            coat_ior: Input::Constant(1.6),
            coat_darkening: Input::Constant(1.0),
            fuzz_weight: Input::Constant(0.0),
            fuzz_color: Input::Constant([1.0, 1.0, 1.0]),
            fuzz_roughness: Input::Constant(0.5),
            thin_film_weight: Input::Constant(0.0),
            thin_film_thickness: Input::Constant(0.5),
            thin_film_ior: Input::Constant(1.4),
            subsurface_weight: Input::Constant(0.0),
            subsurface_color: Input::Constant([0.8, 0.8, 0.8]),
            subsurface_radius: Input::Constant(1.0),
            subsurface_radius_scale: Input::Constant([1.0, 0.5, 0.25]),
            subsurface_scatter_anisotropy: Input::Constant(0.0),
            transmission_weight: Input::Constant(0.0),
            transmission_color: Input::Constant([1.0, 1.0, 1.0]),
            transmission_depth: Input::Constant(0.0),
            geometry_thin_walled: Input::Constant(false),
            emission_luminance: Input::Constant(0.0),
            emission_color: Input::Constant([1.0, 1.0, 1.0]),
            geometry_opacity: Input::Constant(1.0),
            geometry_normal: Input::Constant([0.0, 0.0, 1.0]),
            geometry_normal_space: NormalSpace::Tangent,
            geometry_coat_normal: Input::Constant([0.0, 0.0, 1.0]),
            geometry_coat_normal_space: NormalSpace::Tangent,
            base_height: Input::Constant(0.0),
            coat_height: Input::Constant(0.0),
            ambient_occlusion: Input::Constant(1.0),
            alpha_cutout: None,
            double_sided: false,
        }
    }

    /// Canonical list of the 32 named OpenPBR `1.1.2` BSDF ports supported by this profile.
    pub const NAMED_OPENPBR_INPUTS: [&'static str; 32] = [
        "base_color",
        "base_metalness",
        "specular_roughness",
        "specular_ior",
        "specular_color",
        "specular_roughness_anisotropy",
        "geometry_tangent",
        "coat_weight",
        "coat_color",
        "coat_roughness",
        "coat_ior",
        "coat_darkening",
        "fuzz_weight",
        "fuzz_color",
        "fuzz_roughness",
        "thin_film_weight",
        "thin_film_thickness",
        "thin_film_ior",
        "subsurface_weight",
        "subsurface_color",
        "subsurface_radius",
        "subsurface_radius_scale",
        "subsurface_scatter_anisotropy",
        "transmission_weight",
        "transmission_color",
        "transmission_depth",
        "geometry_thin_walled",
        "emission_luminance",
        "emission_color",
        "geometry_opacity",
        "geometry_normal",
        "geometry_coat_normal",
    ];
}

/// Evaluated OpenPBR `1.1.2` surface point sample prior to engine-specific PBR mapping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EvaluatedOpenPbr {
    /// Clamped linear RGB base color.
    pub base_color: Vec3,
    /// Clamped metalness `[0, 1]`.
    pub base_metalness: f32,
    /// Clamped specular perceptual roughness `[0, 1]`.
    pub specular_roughness: f32,
    /// Clamped dielectric IOR `[1, 3]`.
    pub specular_ior: f32,
    /// Non-negative dielectric reflection tint.
    pub specular_color: Vec3,
    /// Clamped anisotropy strength `[0, 1]`.
    pub specular_roughness_anisotropy: f32,
    /// Unit tangent vector.
    pub geometry_tangent: Vec3,
    /// Clamped clearcoat weight `[0, 1]`.
    pub coat_weight: f32,
    /// Clamped coat tint `[0, 1]^3`.
    pub coat_color: Vec3,
    /// Clamped coat roughness `[0, 1]`.
    pub coat_roughness: f32,
    /// Clamped coat IOR `[1, 3]`.
    pub coat_ior: f32,
    /// Clamped coat darkening `[0, 1]`.
    pub coat_darkening: f32,
    /// Clamped fuzz weight `[0, 1]`.
    pub fuzz_weight: f32,
    /// Clamped fuzz tint `[0, 1]^3`.
    pub fuzz_color: Vec3,
    /// Clamped fuzz roughness `[0, 1]`.
    pub fuzz_roughness: f32,
    /// Clamped thin-film weight `[0, 1]`.
    pub thin_film_weight: f32,
    /// Non-negative thin-film thickness in micrometers.
    pub thin_film_thickness: f32,
    /// Clamped thin-film IOR `[1, 3]`.
    pub thin_film_ior: f32,
    /// Clamped subsurface weight `[0, 1]`.
    pub subsurface_weight: f32,
    /// Clamped subsurface color `[0, 1]^3`.
    pub subsurface_color: Vec3,
    /// Non-negative subsurface radius in meters.
    pub subsurface_radius: f32,
    /// Non-negative RGB subsurface radius scale.
    pub subsurface_radius_scale: Vec3,
    /// Clamped subsurface phase anisotropy `[-1, 1]`.
    pub subsurface_scatter_anisotropy: f32,
    /// Clamped specular transmission weight `[0, 1]`.
    pub transmission_weight: f32,
    /// Clamped transmission color `[0, 1]^3`.
    pub transmission_color: Vec3,
    /// Non-negative transmission reference depth in meters.
    pub transmission_depth: f32,
    /// Thin-walled flag.
    pub geometry_thin_walled: bool,
    /// Non-negative emission luminance in nits.
    pub emission_luminance: f32,
    /// Non-negative RGB emission color.
    pub emission_color: Vec3,
    /// Clamped opacity `[0, 1]`.
    pub geometry_opacity: f32,
    /// Unit tangent-space base normal.
    pub geometry_normal: Vec3,
    /// Unit tangent-space coat normal.
    pub geometry_coat_normal: Vec3,
    /// Signed base displacement along geometric normal in meters.
    pub base_height: f32,
    /// Signed coat bump height in meters/normalized units.
    pub coat_height: f32,
    /// Clamped diffuse ambient occlusion `[0, 1]`.
    pub ambient_occlusion: f32,
}

/// Resolved Bevy `0.20.1` `PbrInput` properties after applying OpenPBR optical bridges
/// (substrate coat darkening, coat roughness broadening, Airy thin-film reflectance, fuzz edge
/// tinting, and subsurface diffuse transmission).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BevyPbrMappedSample {
    /// Linear RGBA base color after subsurface, coat darkening, and fuzz tinting.
    pub base_color: [f32; 4],
    /// Broadened perceptual roughness `[0.045, 1.0]`.
    pub perceptual_roughness: f32,
    /// Conductor metalness `[0, 1]`.
    pub metallic: f32,
    /// Per-channel Bevy reflectance (`F0 = 0.16 * reflectance^2`) incorporating Airy thin film.
    pub reflectance: [f32; 3],
    /// Dielectric IOR.
    pub ior: f32,
    /// Clearcoat lobe weight `[0, 1]`.
    pub clearcoat: f32,
    /// Clearcoat perceptual roughness `[0.045, 1.0]`.
    pub clearcoat_perceptual_roughness: f32,
    /// Diffuse transmission weight mapped from `subsurface_weight`.
    pub diffuse_transmission: f32,
    /// Specular transmission weight.
    pub specular_transmission: f32,
    /// Volume attenuation color.
    pub attenuation_color: [f32; 3],
    /// Volume attenuation distance in meters (`INFINITY` when disabled).
    pub attenuation_distance: f32,
    /// Specular anisotropy strength `[0, 1]`.
    pub anisotropy_strength: f32,
    /// Linear RGB emissive radiance.
    pub emissive: [f32; 3],
    /// Tangent-space base normal.
    pub tangent_normal: [f32; 3],
    /// Tangent-space clearcoat normal.
    pub coat_tangent_normal: [f32; 3],
    /// Signed vertex normal displacement in meters (`base_height`).
    pub vertex_normal_displacement_m: f32,
    /// Multiplicative diffuse ambient occlusion `[0, 1]`.
    pub diffuse_occlusion: f32,
}

/// CPU surface sample context used for deterministic testing, parity checks, and compile-time UV baking.
#[derive(Debug, Clone)]
pub struct SurfaceSampleCtx {
    /// Primary UV0 coordinates.
    pub uv: Vec2,
    /// Local/object-space surface coordinates (`TexCoord.Object`).
    pub object_position: Vec3,
    /// Normalized local bounding-box surface coordinates (`TexCoord.Generated`).
    pub generated_position: Option<Vec3>,
    /// World-space surface coordinates (`NewGeometry.Position`).
    pub world_position: Vec3,
    /// World-space geometric normal.
    pub world_normal: Vec3,
    /// World-space +U tangent and sign for the UV tangent frame.
    pub world_tangent: [f32; 4],
    /// World up direction (`+Z` in Blender authoring space, `+Y` in Bevy world space).
    pub up_vector: Vec3,
    /// Clamped view cosine `dot(N, V)` in `[0, 1]`.
    pub ndotv: f32,
    /// Whether the sampled triangle is back-facing.
    pub backfacing: bool,
    /// Static baked ambient occlusion `[0, 1]`.
    pub baked_ao: f32,
    /// Per-object deterministic random scalar (`ShaderNodeObjectInfo.Random`).
    pub object_random: f32,
    /// Object-to-world transform in Blender's Z-up axes.
    pub world_from_object: bevy_math::Affine3A,
    /// World-to-camera transform into Cycles camera space (`+Z` forward).
    pub camera_from_world: bevy_math::Affine3A,
    /// Dynamic runtime parameter values keyed by parameter name.
    pub params: BTreeMap<String, f32>,
    /// Mesh or instance vector attributes keyed by attribute name.
    pub vec_attributes: BTreeMap<String, Vec3>,
    /// Alpha channel of color attributes keyed by attribute name. Absent names read `1.0`.
    pub attribute_alpha: BTreeMap<String, f32>,
    /// Sampled raw RGB texture values keyed by texture `slot_name` (in `[0, 1]` before encoding decode).
    pub textures_rgb: BTreeMap<String, Vec3>,
    /// Sampled raw alpha channel values keyed by texture `slot_name`.
    pub textures_alpha: BTreeMap<String, f32>,
    /// Image texels keyed by texture `slot_name`, for textures sampled at a computed coordinate.
    /// A slot without an image reads [`Self::textures_rgb`] instead.
    pub images: BTreeMap<String, std::sync::Arc<images::SampledImage>>,
}

impl Default for SurfaceSampleCtx {
    fn default() -> Self {
        Self::standard_test()
    }
}

impl SurfaceSampleCtx {
    /// Creates a neutral surface sample at `UV = (0.5, 0.5)` with `+Z` normal and `N·V = 0.85`.
    pub fn standard_test() -> Self {
        Self {
            uv: Vec2::new(0.5, 0.5),
            object_position: Vec3::ZERO,
            generated_position: None,
            world_position: Vec3::ZERO,
            world_normal: Vec3::Z,
            world_tangent: [1.0, 0.0, 0.0, 1.0],
            up_vector: Vec3::Z,
            ndotv: 0.85,
            backfacing: false,
            baked_ao: 1.0,
            object_random: 0.0,
            world_from_object: bevy_math::Affine3A::IDENTITY,
            camera_from_world: bevy_math::Affine3A::IDENTITY,
            params: BTreeMap::new(),
            vec_attributes: BTreeMap::new(),
            attribute_alpha: BTreeMap::new(),
            textures_rgb: BTreeMap::new(),
            textures_alpha: BTreeMap::new(),
            images: BTreeMap::new(),
        }
    }
}

/// RGBA8 image buffer produced by compile-time UV baking of static procedural shader expressions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BakedRgba8Image {
    /// Image width in texels.
    pub width: u32,
    /// Image height in texels.
    pub height: u32,
    /// Texture encoding (`Srgb`, `Linear`, or `TangentNormal`).
    pub encoding: TextureEncoding,
    /// Row-major 4-byte-per-pixel RGBA8 buffer (`width * height * 4` bytes).
    pub rgba8: Vec<u8>,
}
