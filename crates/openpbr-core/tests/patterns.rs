//! Procedural pattern textures against values evaluated by Blender `5.2.0` itself (geometry
//! node trees storing each output as a named attribute, one point per entry of `POINTS`).

use bevy_math::{Vec3, Vec4};
use openpbr_core::SurfaceSampleCtx;
use openpbr_core::expr::{
    BlenderNoiseType, ExprGraph, ExprNode, VoronoiFeature, VoronoiMetric, VoronoiOutput,
};
use openpbr_core::math::eval_expr_vec3;
use openpbr_core::patterns::{
    BrickLayout, BrickParams, GaborParams, brick, gabor_2d, gabor_3d, magic, white_noise,
};

const POINTS: [[f32; 3]; 4] = [
    [0.1, 0.2, 0.3],
    [0.73, -0.41, 1.9],
    [-2.37, 0.55, -0.81],
    [1.234, 3.21, -0.45],
];

fn close(label: &str, got: f32, expected: f32) {
    assert!(
        (got - expected).abs() < 2e-4,
        "{label}: got {got}, Blender {expected}"
    );
}

fn close3(label: &str, got: Vec3, expected: [f32; 3]) {
    for (axis, (g, e)) in got.to_array().into_iter().zip(expected).enumerate() {
        close(&format!("{label}[{axis}]"), g, e);
    }
}

#[test]
fn magic_matches_blender_at_several_depths() {
    let cases: [(u8, f32, f32, [[f32; 3]; 4]); 3] = [
        (
            0,
            5.0,
            1.0,
            [
                [0.174_856, 0.358_169, 1.0],
                [0.933_38, 0.087_834, 0.385_967],
                [0.610_795, 0.228_915, 0.996_567],
                [0.814_772, 0.786_869, 0.007_388],
            ],
        ),
        (
            2,
            5.0,
            1.0,
            [
                [0.887_124, 0.903_017, 1.0],
                [0.224_512, 0.553_782, 0.385_967],
                [0.083_563, 0.407_487, 0.996_567],
                [0.236_814, 0.799_15, 0.007_388],
            ],
        ),
        (
            10,
            2.3,
            2.5,
            [
                [0.000_232, 0.041_977, 0.905_482],
                [0.065_613, 0.757_893, 0.906_83],
                [0.029_037, 0.944_305, 0.881_631],
                [0.943_598, 0.059_095, 0.082_15],
            ],
        ),
    ];
    for (depth, scale, distortion, expected) in cases {
        for (p, e) in POINTS.iter().zip(expected) {
            let color = magic(Vec3::from_array(*p), scale, distortion, depth);
            close3(&format!("magic depth {depth}"), color, e);
        }
    }
}

#[test]
fn brick_matches_blender_defaults_and_custom_layout() {
    let default = BrickParams {
        color1: Vec3::splat(0.8),
        color2: Vec3::splat(0.2),
        mortar: Vec3::ZERO,
        scale: 5.0,
        mortar_size: 0.02,
        mortar_smooth: 0.1,
        bias: 0.0,
        brick_width: 0.5,
        row_height: 0.25,
    };
    let layout = BrickLayout::default();
    let gray = [0.0, 0.682_374, 0.0, 0.556_269];
    for ((p, c), f) in POINTS.iter().zip(gray).zip([1.0, 0.0, 1.0, 0.0]) {
        let out = brick(Vec3::from_array(*p), &default, layout);
        close3("brick color", out.color, [c, c, c]);
        close("brick fac", out.fac, f);
    }

    let custom = BrickParams {
        color1: Vec3::new(0.7, 0.1, 0.2),
        color2: Vec3::new(0.1, 0.6, 0.3),
        mortar: Vec3::new(0.05, 0.05, 0.4),
        scale: 3.0,
        mortar_size: 0.1,
        mortar_smooth: 0.8,
        bias: 0.2,
        brick_width: 0.8,
        row_height: 0.3,
    };
    let layout = BrickLayout {
        offset: 0.3,
        offset_frequency: 3,
        squash: 1.5,
        squash_frequency: 2,
    };
    let colors = [
        [0.05, 0.05, 0.4],
        [0.061_526, 0.065_818, 0.394_14],
        [0.118_041, 0.559_545, 0.300_931],
        [0.058_407, 0.068_416, 0.394_66],
    ];
    let facs = [1.0, 0.957_031, 0.042_964, 0.957_034];
    for ((p, c), f) in POINTS.iter().zip(colors).zip(facs) {
        let out = brick(Vec3::from_array(*p), &custom, layout);
        close3("custom brick color", out.color, c);
        close("custom brick fac", out.fac, f);
    }
}

fn check_gabor(label: &str, params: &GaborParams, three_d: bool, expected: [[f32; 4]; 3]) {
    let [value, phase, intensity] = expected;
    for (i, p) in POINTS.iter().enumerate() {
        let p = Vec3::from_array(*p);
        let out = if three_d {
            gabor_3d(p, params)
        } else {
            gabor_2d(p, params)
        };
        close(&format!("{label} value {i}"), out.value, value[i]);
        close(&format!("{label} phase {i}"), out.phase, phase[i]);
        close(
            &format!("{label} intensity {i}"),
            out.intensity,
            intensity[i],
        );
    }
}

#[test]
fn gabor_matches_blender() {
    let default_2d = GaborParams {
        scale: 5.0,
        frequency: 2.0,
        anisotropy: 1.0,
        orientation: Vec3::new(std::f32::consts::FRAC_PI_4, 0.0, 0.0),
    };
    check_gabor(
        "2d",
        &default_2d,
        false,
        [
            [0.423_616, 0.466_875, 0.572_746, 0.553_384],
            [0.224_545, 0.385_784, 0.623_329, 0.838_11],
            [0.154_744, 0.100_745, 0.207_952, 0.125_516],
        ],
    );
    let iso_2d = GaborParams {
        scale: 2.5,
        frequency: 3.0,
        anisotropy: 0.3,
        orientation: Vec3::new(1.2, 0.0, 0.0),
    };
    check_gabor(
        "2d isotropic",
        &iso_2d,
        false,
        [
            [0.440_896, 0.318_604, 0.504_533, 0.349_388],
            [0.349_121, 0.132_377, 0.995_06, 0.117_802],
            [0.145_532, 0.490_849, 0.292_158, 0.446_646],
        ],
    );
    let default_3d = GaborParams {
        orientation: Vec3::new(std::f32::consts::SQRT_2, std::f32::consts::SQRT_2, 0.0),
        ..default_2d
    };
    check_gabor(
        "3d",
        &default_3d,
        true,
        [
            [0.368_523, 0.491_496, 0.451_389, 0.682_481],
            [0.321_18, 0.010_383, 0.106_015, 0.789_386],
            [0.291_638, 0.260_909, 0.157_332, 0.376_43],
        ],
    );
    let iso_3d = GaborParams {
        orientation: Vec3::new(0.2, 0.9, -0.4),
        anisotropy: 0.5,
        ..iso_2d
    };
    check_gabor(
        "3d isotropic",
        &iso_3d,
        true,
        [
            [0.579_098, 0.530_58, 0.621_925, 0.428_155],
            [0.913_675, 0.570_129, 0.814_089, 0.359_69],
            [0.306_47, 0.143_394, 0.265_049, 0.186_187],
        ],
    );
}

#[test]
fn white_noise_matches_blender_in_all_dimensions() {
    let cases: [(u8, [[f32; 3]; 4]); 4] = [
        (
            1,
            [
                [0.370_781, 0.400_851, 0.592_835],
                [0.717_288, 0.967_528, 0.023_892],
                [0.079_72, 0.387_49, 0.494_11],
                [0.193_867, 0.570_074, 0.927_029],
            ],
        ),
        (
            2,
            [
                [0.964_46, 0.755_774, 0.475_555],
                [0.081_529, 0.784_795, 0.866_31],
                [0.498_93, 0.218_045, 0.859_243],
                [0.648_704, 0.085_598, 0.543_938],
            ],
        ),
        (
            3,
            [
                [0.374_318, 0.088_669, 0.189_994],
                [0.242_821, 0.015_084, 0.880_96],
                [0.184_46, 0.719_944, 0.653_365],
                [0.228_122, 0.920_155, 0.909_889],
            ],
        ),
        (
            4,
            [
                [0.630_185, 0.069_592, 0.305_658],
                [0.977_497, 0.612_66, 0.960_701],
                [0.493_426, 0.903_633, 0.152_917],
                [0.388_909, 0.729_33, 0.240_813],
            ],
        ),
    ];
    for (dims, expected) in cases {
        for (p, e) in POINTS.iter().zip(expected) {
            // The reference tree feeds position.x into `W`.
            let out = white_noise(Vec4::new(p[0], p[1], p[2], p[0]), dims);
            close(&format!("white noise {dims}D value"), out.value, e[0]);
            close3(&format!("white noise {dims}D color"), out.color, e);
        }
    }
}

#[test]
fn voronoi_1d_distance_to_edge_matches_blender() {
    let cases = [
        (false, [0.270_197, 0.202, 0.135_485, 0.110_996]),
        (true, [0.436_681, 0.326_465, 0.218_966, 0.179_388]),
    ];
    for (normalize, expected) in cases {
        for (p, e) in POINTS.iter().zip(expected) {
            let mut graph = ExprGraph::default();
            let w = graph.const_f32(p[0]);
            let [
                scale,
                detail,
                roughness,
                lacunarity,
                smoothness,
                exponent,
                randomness,
            ] = [3.0, 1.5, 0.5, 2.0, 1.0, 0.5, 0.8].map(|v| graph.const_f32(v));
            let vector = graph.const_vec3([0.0; 3]);
            let node = graph.push(ExprNode::BlenderVoronoi {
                vector,
                w,
                scale,
                detail,
                roughness,
                lacunarity,
                smoothness,
                exponent,
                randomness,
                dimensions: 1,
                feature: VoronoiFeature::DistanceToEdge,
                metric: VoronoiMetric::Euclidean,
                normalize,
                output: VoronoiOutput::Distance,
            });
            let got = eval_expr_vec3(node, &graph, &SurfaceSampleCtx::standard_test()).x;
            close("voronoi 1D distance to edge", got, e);
        }
    }
}

#[test]
fn voronoi_2d_smooth_f1_position_keeps_z_zero() {
    // Blender smooths a 2D position as a float2, so its Z output is exactly zero; the
    // smoothing correction used to leak into Z (`texture/voronoi_smooth_f1` parity).
    for p in POINTS {
        let mut graph = ExprGraph::default();
        let vector = graph.const_vec3(p);
        let w = graph.const_f32(0.0);
        let [
            scale,
            detail,
            roughness,
            lacunarity,
            smoothness,
            exponent,
            randomness,
        ] = [5.0, 2.0, 0.5, 2.0, 1.0, 0.5, 1.0].map(|v| graph.const_f32(v));
        let node = graph.push(ExprNode::BlenderVoronoi {
            vector,
            w,
            scale,
            detail,
            roughness,
            lacunarity,
            smoothness,
            exponent,
            randomness,
            dimensions: 2,
            feature: VoronoiFeature::SmoothF1,
            metric: VoronoiMetric::Euclidean,
            normalize: false,
            output: VoronoiOutput::Position,
        });
        let got = eval_expr_vec3(node, &graph, &SurfaceSampleCtx::standard_test());
        assert!(got.x.is_finite() && got.y.is_finite());
        assert_eq!(
            got.z.abs().to_bits(),
            0,
            "2D smooth F1 position {got} at {p:?}"
        );
    }
}

#[test]
fn high_detail_distorted_noise_matches_cycles_bit_for_bit() {
    // Cycles CPU renders of Blender's `texture/noise` and `texture/noise_lacunarity` tests:
    // 3D fBM, Detail 15, Roughness 0.75, Distortion 5, normalized Color, at Generated
    // coordinates (the exact float32 probe positions). Octaves reach coordinates near 1e5, so
    // this needs Cycles' rounding, and one ulp of input changes the result.
    let cases = [
        (
            [0.812_625, 0.812_75, 0.5],
            1.0,
            2.0,
            [0.548_229_16, 0.420_487_3, 0.468_057_8],
        ),
        (
            [0.312_625, 0.312_749_98, 0.5],
            0.5,
            5.0,
            [0.440_639_08, 0.508_870_84, 0.450_817_94],
        ),
    ];
    for (point, scale, lacunarity, expected) in cases {
        let mut graph = ExprGraph::default();
        let vector = graph.const_vec3(point);
        let [
            w,
            scale,
            detail,
            roughness,
            lacunarity,
            offset,
            gain,
            distortion,
        ] = [0.0, scale, 15.0, 0.75, lacunarity, 0.0, 1.0, 5.0].map(|v| graph.const_f32(v));
        let node = graph.push(ExprNode::BlenderNoise {
            vector,
            w,
            scale,
            detail,
            roughness,
            lacunarity,
            offset,
            gain,
            distortion,
            dimensions: 3,
            noise_type: BlenderNoiseType::Fbm,
            normalize: true,
            output_color: true,
        });
        let got = eval_expr_vec3(node, &graph, &SurfaceSampleCtx::standard_test());
        for (axis, (g, e)) in got.to_array().into_iter().zip(expected).enumerate() {
            assert!((g - e).abs() < 1e-6, "noise[{axis}]: got {g}, Cycles {e}");
        }
    }
}
