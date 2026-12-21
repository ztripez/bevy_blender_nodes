//! Parses and type-checks the WGSL emitted for every procedural texture expression with `naga`.

use openpbr_core::expr::{
    BlenderNoiseType, ExprGraph, ExprId, ExprNode, GeometryInput, TexProjectionKind,
    VectorMappingType, VoronoiFeature, VoronoiMetric, VoronoiOutput, WaveBandsDir, WaveKind,
    WaveProfile, WaveRingsDir,
};
use openpbr_core::image_sample::{ImageExtension, ImageInterpolation};
use openpbr_core::patterns::{BrickLayout, GaborOutput};
use openpbr_core::sky::SkyModelParams;
use openpbr_core::sky_nishita::NishitaParams;
use openpbr_core::wesl::{WeslBindingResolver, emit_expr_ssa_bindings, openpbr_wesl_library};
use openpbr_core::{AttributeBinding, TextureBinding};

struct Constants;

impl WeslBindingResolver for Constants {
    fn resolve_param(&self, _name: &str, default_value: f32) -> String {
        format!("{default_value:?}")
    }
    fn resolve_attribute(&self, _attr: &AttributeBinding) -> String {
        "vec3<f32>(0.0)".into()
    }
    fn resolve_texture_vec3(&self, _tex: &TextureBinding) -> String {
        "vec3<f32>(0.0)".into()
    }
    fn resolve_texture_scalar(&self, _tex: &TextureBinding) -> String {
        "0.0".into()
    }
    fn resolve_geometry(&self, _input: GeometryInput) -> String {
        "point".into()
    }
}

fn texture_nodes(graph: &mut ExprGraph) -> Vec<ExprId> {
    let v = graph.push(ExprNode::Geometry(GeometryInput::ObjectPosition));
    let s = graph.const_f32(0.5);
    let mut ids = vec![
        graph.push(ExprNode::VectorMapping {
            vector: v,
            location: v,
            rotation: v,
            scale: v,
            kind: VectorMappingType::Normal,
        }),
        graph.push(ExprNode::BlenderNoise {
            vector: v,
            w: s,
            scale: s,
            detail: s,
            roughness: s,
            lacunarity: s,
            offset: s,
            gain: s,
            distortion: s,
            dimensions: 4,
            noise_type: BlenderNoiseType::HybridMultifractal,
            normalize: true,
            output_color: true,
        }),
        graph.push(ExprNode::BlenderWave {
            vector: v,
            scale: s,
            distortion: s,
            detail: s,
            detail_scale: s,
            detail_roughness: s,
            phase_offset: s,
            kind: WaveKind::Rings,
            bands_dir: WaveBandsDir::X,
            rings_dir: WaveRingsDir::Spherical,
            profile: WaveProfile::Triangle,
        }),
        graph.push(ExprNode::BlenderVoronoi {
            vector: v,
            w: s,
            scale: s,
            detail: s,
            roughness: s,
            lacunarity: s,
            smoothness: s,
            exponent: s,
            randomness: s,
            dimensions: 2,
            feature: VoronoiFeature::NSphereRadius,
            metric: VoronoiMetric::Minkowski,
            normalize: false,
            output: VoronoiOutput::Radius,
        }),
    ];
    ids.extend(pattern_nodes(graph, v, s));
    ids.extend(sky_and_projection_nodes(graph, v));
    ids
}

fn sky_and_projection_nodes(graph: &mut ExprGraph, v: ExprId) -> Vec<ExprId> {
    let proj = graph.push(ExprNode::TexProjection {
        coord: v,
        kind: TexProjectionKind::Equirectangular,
    });
    let tb = TextureBinding::srgb_color("Env");
    let tex_node = graph.push(ExprNode::Texture(tb.clone()));
    vec![
        graph.push(ExprNode::ImageSample {
            binding: tb.clone(),
            image_name: None,
            tex_node,
            vector: proj,
            interpolation: ImageInterpolation::Linear,
            extension: ImageExtension::Repeat,
            box_blend: None,
            unassociate_alpha: false,
        }),
        graph.push(ExprNode::ImageSample {
            binding: tb,
            image_name: None,
            tex_node,
            vector: v,
            interpolation: ImageInterpolation::Cubic,
            extension: ImageExtension::Mirror,
            box_blend: Some(0.5),
            unassociate_alpha: false,
        }),
        graph.push(ExprNode::SkyTexture {
            vector: v,
            params: Box::new(SkyModelParams::preetham([0.6, -0.1, 0.7], 2.2)),
        }),
        graph.push(ExprNode::SkyTexture {
            vector: v,
            params: Box::new(SkyModelParams::hosek_wilkie([0.6, -0.1, 0.7], 3.0, 0.3)),
        }),
        graph.push(ExprNode::SkyTexture {
            vector: v,
            params: Box::new(SkyModelParams::Nishita(NishitaParams::precompute(
                true, true, 0.0095, 1.0, 0.25, 0.1, 100.0, 1.0, 1.0, 1.0,
            ))),
        }),
    ]
}

fn pattern_nodes(graph: &mut ExprGraph, v: ExprId, s: ExprId) -> [ExprId; 4] {
    [
        graph.push(ExprNode::WhiteNoise {
            vector: v,
            w: s,
            dimensions: 4,
            output_color: true,
        }),
        graph.push(ExprNode::Magic {
            vector: v,
            scale: s,
            distortion: s,
            depth: 10,
            output_color: false,
        }),
        graph.push(ExprNode::Brick {
            vector: v,
            color1: v,
            color2: v,
            mortar: v,
            scale: s,
            mortar_size: s,
            mortar_smooth: s,
            bias: s,
            brick_width: s,
            row_height: s,
            layout: BrickLayout::default(),
            output_fac: false,
        }),
        graph.push(ExprNode::Gabor {
            vector: v,
            scale: s,
            frequency: s,
            anisotropy: s,
            orientation: v,
            three_d: true,
            output: GaborOutput::Phase,
        }),
    ]
}

#[test]
fn emitted_texture_wgsl_type_checks() {
    let mut graph = ExprGraph::default();
    let ids = texture_nodes(&mut graph);
    let body = emit_expr_ssa_bindings(&graph, None, "e", &Constants);
    let sum: Vec<String> = ids.iter().map(|id| format!("e{}", id.0)).collect();
    let source = format!(
        "{}\nfn probe(point: vec3<f32>) -> vec3<f32> {{\n{body}    return {};\n}}\n",
        openpbr_wesl_library(),
        sum.join(" + ")
    );
    let module = match naga::front::wgsl::parse_str(&source) {
        Ok(module) => module,
        Err(error) => panic!("{}", error.emit_to_string(&source)),
    };
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    );
    if let Err(error) = validator.validate(&module) {
        panic!("{}", error.emit_to_string(&source));
    }
}
