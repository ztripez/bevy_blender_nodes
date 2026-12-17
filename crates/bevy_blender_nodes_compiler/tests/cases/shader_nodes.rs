//! Converter and vector nodes, checked against values from the Cycles kernels.

use super::node;
use super::shader_support::*;
use bevy_blender_nodes_ir::{GraphNodeIr, NodeSocketIr, SocketValue};
use bevy_math::Vec3;
use openpbr_core::SurfaceSampleCtx;

/// Evaluates output `socket` of `source` through an Emission shader.
fn value(source: GraphNodeIr, socket: &str) -> Vec3 {
    let lowered = emission(vec![source], vec![], ("Node", socket));
    assert!(errors(&lowered).is_empty(), "{:?}", lowered.diagnostics);
    sample(&lowered, &SurfaceSampleCtx::standard_test())
}

fn converter(
    bl_idname: &str,
    properties: &[(&str, SocketValue)],
    inputs: Vec<NodeSocketIr>,
    outputs: &[&str],
) -> GraphNodeIr {
    let outputs = outputs
        .iter()
        .map(|name| out(name, "NodeSocketFloat"))
        .collect();
    node("Node", bl_idname, properties, inputs, outputs)
}

#[test]
fn squeeze_is_a_logistic_step() {
    let squeeze = converter(
        "ShaderNodeSqueeze",
        &[],
        vec![
            float("Value", 1.0),
            float("Width", 2.0),
            float("Center", 0.5),
        ],
        &["Value"],
    );
    close(value(squeeze, "Value"), Vec3::splat(0.731_058_6));
}

#[test]
fn normal_returns_its_direction_and_dot() {
    let normal = || {
        let mut n = converter(
            "ShaderNodeNormal",
            &[],
            vec![vector("Normal", [0.0, 3.0, 4.0])],
            &["Normal", "Dot"],
        );
        n.outputs[0].default_value = Some(SocketValue::Vec3([0.0, 0.0, 2.0]));
        n
    };
    close(value(normal(), "Normal"), Vec3::Z);
    close(value(normal(), "Dot"), Vec3::splat(0.8));
}

fn rotate(mode: &str, invert: bool, rotation: [f32; 3]) -> GraphNodeIr {
    converter(
        "ShaderNodeVectorRotate",
        &[
            ("rotation_type", text(mode)),
            ("invert", SocketValue::Bool(invert)),
        ],
        vec![
            vector("Vector", [2.0, 1.0, 1.0]),
            vector("Center", [1.0, 1.0, 1.0]),
            vector("Axis", [0.0, 0.0, 5.0]),
            float("Angle", std::f32::consts::FRAC_PI_2),
            vector("Rotation", rotation),
        ],
        &["Vector"],
    )
}

#[test]
fn vector_rotate_modes() {
    let quarter = std::f32::consts::FRAC_PI_2;
    close(
        value(rotate("AXIS_ANGLE", false, [0.0; 3]), "Vector"),
        Vec3::new(1.0, 2.0, 1.0),
    );
    close(
        value(rotate("Z_AXIS", true, [0.0; 3]), "Vector"),
        Vec3::new(1.0, 0.0, 1.0),
    );
    // X first leaves +X alone, then Y turns it to -Z.
    close(
        value(
            rotate("EULER_XYZ", false, [quarter, quarter, 0.0]),
            "Vector",
        ),
        Vec3::new(1.0, 1.0, 0.0),
    );
}

#[test]
fn blackbody_matches_the_cycles_fit() {
    let blackbody = converter(
        "ShaderNodeBlackbody",
        &[],
        vec![float("Temperature", 6500.0)],
        &["Color"],
    );
    close(
        value(blackbody, "Color"),
        Vec3::new(1.042_55, 0.984_05, 1.035_27),
    );
}

#[test]
fn wavelength_samples_the_cie_table() {
    let at = |nm: f32| {
        converter(
            "ShaderNodeWavelength",
            &[],
            vec![float("Wavelength", nm)],
            &["Color"],
        )
    };
    // XYZ at 600 nm is (1.0622, 0.6310, 0.0008).
    close(value(at(600.0), "Color"), Vec3::new(0.981_1, 0.061_1, 0.0));
    close(value(at(900.0), "Color"), Vec3::ZERO);
}

fn tiling(sides: f32, roundness: f32) -> GraphNodeIr {
    converter(
        "ShaderNodeRadialTiling",
        &[("normalize", SocketValue::Bool(false))],
        vec![
            vector("Vector", [0.0, 1.0, 0.0]),
            float("Sides", sides),
            float("Roundness", roundness),
        ],
        &[
            "Segment Coordinates",
            "Segment ID",
            "Segment Width",
            "Segment Rotation",
        ],
    )
}

#[test]
fn radial_tiling_sharp_square() {
    let quarter = std::f32::consts::FRAC_PI_4;
    // +Y starts the second quadrant, 45 degrees before its bisector.
    close(value(tiling(4.0, 0.0), "Segment ID"), Vec3::splat(1.0));
    close(value(tiling(4.0, 0.0), "Segment Width"), Vec3::splat(1.0));
    close(
        value(tiling(4.0, 0.0), "Segment Rotation"),
        Vec3::splat(3.0 * quarter),
    );
    let half = std::f32::consts::FRAC_1_SQRT_2;
    close(
        value(tiling(4.0, 0.0), "Segment Coordinates"),
        Vec3::new(-half, half, 0.0),
    );
}

#[test]
fn rounded_radial_tiling_is_rejected() {
    let lowered = emission(vec![tiling(4.0, 0.5)], vec![], ("Node", "Segment ID"));
    assert!(!errors(&lowered).is_empty());
}
