//! Transpiles [`GeoSsaProgram`] stages (`CpuCreation` and `DynamicPose`) and Blender
//! [`DriverExprIr`] expressions into native, zero-overhead Rust source code.

use crate::{
    analysis::{CompiledAssetBundle, CompiledMaterialEntry},
    geo_lower::{
        ArcDefinition, ArcMeasurement, AttrStorageType, CurveResampleMode, DomainSizeComponent,
        GeoInstr, GeoReg, GeoSsaProgram, HashDataType, MatrixSvdOut, RadialTilingOut,
        RandomDataType, SampleCurveOutput, SeparateTransformOut, SplineParamKind, StatisticKind,
        SwitchValueType, TransferPatternsSource,
    },
};
use bevy_blender_nodes_core::{
    AccumulateMode, AlignAxis, AlignPivot, CircleFillType, CurveType, DeleteMode, FieldStatOp,
    FieldValueType, FillMode, FillRule, FilletMode, QuadMode, RenameAttrMode, TransferPatternMode,
    VectorRotateMode,
};
use bevy_blender_nodes_ir::{
    AttrDomainIr, ColorRampIr, DriverBinOp, DriverCmpOp, DriverExprIr, DriverFunc, ExecStage,
};
use openpbr_core::expr::{GradientKind, MapRangeInterp};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RustValKind {
    Geo,
    Float,
    Int,
    Bool,
    Vec3,
    /// Linear RGBA as `Vec4`; only used where alpha may differ from 1.
    Color,
    Quat,
    Dyn,
    Mat4,
}

impl RustValKind {
    pub(crate) const fn rust_type_str(self) -> &'static str {
        match self {
            Self::Geo => "Arc<GeoData>",
            Self::Float => "f32",
            Self::Int => "i32",
            Self::Bool => "bool",
            Self::Vec3 => "Vec3",
            Self::Color => "Vec4",
            Self::Quat => "Quat",
            Self::Dyn => "DynamicVal",
            Self::Mat4 => "Mat4",
        }
    }

    pub(crate) const fn default_expr_str(self) -> &'static str {
        match self {
            Self::Geo => "Arc::new(GeoData::default())",
            Self::Float => "0.0_f32",
            Self::Int => "0_i32",
            Self::Bool => "false",
            Self::Vec3 => "Vec3::ZERO",
            Self::Color => "Vec4::ZERO",
            Self::Quat => "Quat::IDENTITY",
            Self::Dyn => "DynamicVal::Empty",
            Self::Mat4 => "Mat4::IDENTITY",
        }
    }
}

fn infer_register_kinds(prog: &GeoSsaProgram) -> Vec<RustValKind> {
    let mut kinds = Vec::with_capacity(prog.instructions.len());
    for instr in &prog.instructions {
        let kind = if instr.produces_geometry() {
            RustValKind::Geo
        } else {
            infer_value_kind(instr, &kinds)
        };
        kinds.push(kind);
    }
    kinds
}

/// Kind of a non-geometry register; `kinds` holds the kinds of all earlier registers.
fn infer_value_kind(instr: &GeoInstr, kinds: &[RustValKind]) -> RustValKind {
    match instr {
        GeoInstr::MeshInput { ty, .. }
        | GeoInstr::FieldNamedAttribute { ty, .. }
        | GeoInstr::BlurAttribute { ty, .. }
        | GeoInstr::SampleCurveValue { ty, .. }
        | GeoInstr::FieldAtIndex { ty, .. } => rust_kind_for_storage_ty(*ty),
        GeoInstr::AccumulateField { ty, .. }
        | GeoInstr::FieldOnDomain { ty, .. }
        | GeoInstr::FieldStat { ty, .. } => rust_kind_for_field_ty(*ty),
        GeoInstr::RandomValue { data_type, .. } => match data_type {
            RandomDataType::Float => RustValKind::Float,
            RandomDataType::Int => RustValKind::Int,
            RandomDataType::Bool => RustValKind::Bool,
            RandomDataType::Vec3 => RustValKind::Vec3,
        },
        GeoInstr::ProceduralTexture { output, .. } => {
            if output.is_vector() {
                RustValKind::Vec3
            } else {
                RustValKind::Float
            }
        }
        GeoInstr::SwitchValue { ty, .. } | GeoInstr::IndexSwitchValue { ty, .. } => {
            let carries_alpha = || {
                let rgba = |r: &GeoReg| may_carry_alpha(kinds, *r);
                match instr {
                    GeoInstr::SwitchValue {
                        if_false, if_true, ..
                    } => rgba(if_false) || rgba(if_true),
                    GeoInstr::IndexSwitchValue { branches, .. } => branches.iter().any(rgba),
                    _ => false,
                }
            };
            match ty {
                // Collection switches have been specialized into geometry switches.
                SwitchValueType::Collection | SwitchValueType::Object => RustValKind::Geo,
                SwitchValueType::Float => RustValKind::Float,
                SwitchValueType::Int => RustValKind::Int,
                SwitchValueType::Bool => RustValKind::Bool,
                SwitchValueType::Color if carries_alpha() => RustValKind::Color,
                SwitchValueType::Vec3 | SwitchValueType::Color => RustValKind::Vec3,
                SwitchValueType::Quat => RustValKind::Quat,
                SwitchValueType::Mat4 => RustValKind::Mat4,
            }
        }
        GeoInstr::MixVec3 {
            a, b, color: true, ..
        } if may_carry_alpha(kinds, *a) || may_carry_alpha(kinds, *b) => RustValKind::Color,
        GeoInstr::Gamma { color, .. } if may_carry_alpha(kinds, *color) => RustValKind::Color,
        GeoInstr::SampleIndex { value_field, .. } => kinds
            .get(value_field.0 as usize)
            .copied()
            .unwrap_or(RustValKind::Float),
        GeoInstr::ZonesVol(zv) => crate::geo_lower::zones_vol::infer_rust_kind(zv, kinds),
        GeoInstr::MeshTopo(op) => op.val_kind(),
        GeoInstr::SpatialQuery(op) => op.val_kind(),
        GeoInstr::GridQuery(op) => op.val_kind(),
        GeoInstr::CurveNode(op) => op.val_kind(),
        GeoInstr::InstanceNode(op) => op.val_kind(),
        _ => fixed_scalar_kind(instr)
            .or_else(|| fixed_compound_kind(instr))
            .unwrap_or(RustValKind::Float),
    }
}

/// Whether register `r` may hold a color whose alpha is not 1.
fn may_carry_alpha(kinds: &[RustValKind], r: GeoReg) -> bool {
    matches!(
        kinds.get(r.0 as usize),
        Some(RustValKind::Color | RustValKind::Dyn)
    )
}

/// Integer, boolean and float results determined by the instruction alone.
fn fixed_scalar_kind(instr: &GeoInstr) -> Option<RustValKind> {
    match instr {
        GeoInstr::InputParam {
            is_int, is_bool, ..
        } => {
            if *is_bool {
                Some(RustValKind::Bool)
            } else if *is_int {
                Some(RustValKind::Int)
            } else {
                Some(RustValKind::Float)
            }
        }
        GeoInstr::ConstInt(_)
        | GeoInstr::MenuParam { .. }
        | GeoInstr::CurveOfPoint { .. }
        | GeoInstr::OffsetPointInCurve {
            validity: false, ..
        }
        | GeoInstr::SplinePointCount
        | GeoInstr::FieldIndex
        | GeoInstr::FieldId
        | GeoInstr::RepeatLoopIteration { .. }
        | GeoInstr::FloatToInt(..)
        | GeoInstr::IntegerMath { .. }
        | GeoInstr::SampleNearest { .. }
        | GeoInstr::DomainSize { .. }
        | GeoInstr::SplineParameter {
            kind: SplineParamKind::Index,
        }
        | GeoInstr::HashValue { .. } => Some(RustValKind::Int),
        GeoInstr::ConstBool(_)
        | GeoInstr::FieldAttributeExists { .. }
        | GeoInstr::CurveEndpointSelection { .. }
        | GeoInstr::OffsetPointInCurve { validity: true, .. }
        | GeoInstr::BooleanMath { .. }
        | GeoInstr::CompareInt { .. }
        | GeoInstr::CompareVector { .. }
        | GeoInstr::CompareScalar { .. }
        | GeoInstr::InvertMatrix {
            want_invertible: true,
            ..
        } => Some(RustValKind::Bool),
        GeoInstr::SampleCurve {
            output: SampleCurveOutput::Radius,
            ..
        }
        | GeoInstr::ArcMeasure {
            output: ArcMeasurement::Radius,
            ..
        }
        | GeoInstr::RotationToQuaternion { .. }
        | GeoInstr::RotationToAxisAngle {
            want_angle: true, ..
        }
        | GeoInstr::RadialTiling {
            output:
                RadialTilingOut::SegmentId
                | RadialTilingOut::SegmentWidth
                | RadialTilingOut::SegmentRotation,
            ..
        } => Some(RustValKind::Float),
        _ => None,
    }
}

/// Vector, rotation and matrix results determined by the instruction alone.
fn fixed_compound_kind(instr: &GeoInstr) -> Option<RustValKind> {
    match instr {
        GeoInstr::VectorParam { .. }
        | GeoInstr::ArcMeasure { .. }
        | GeoInstr::ConstVec3(_)
        | GeoInstr::InstanceScale
        | GeoInstr::FieldPosition
        | GeoInstr::FieldNormal
        | GeoInstr::MixVector { .. }
        | GeoInstr::MixVec3 { .. }
        | GeoInstr::Gamma { .. }
        | GeoInstr::ColorRamp { .. }
        | GeoInstr::VecMathVector { .. }
        | GeoInstr::CombineXyz { alpha: None, .. }
        | GeoInstr::VectorRotate { .. }
        | GeoInstr::RotateVector { .. }
        | GeoInstr::RotationToEuler { .. }
        | GeoInstr::CurveCircleCenter { .. }
        | GeoInstr::SampleCurve { .. }
        | GeoInstr::BoundingBoxBound { .. }
        | GeoInstr::SeparateTransform {
            output: SeparateTransformOut::Translation | SeparateTransformOut::Scale,
            ..
        }
        | GeoInstr::MatrixSvd {
            output: MatrixSvdOut::S,
            ..
        }
        | GeoInstr::TransformPoint { .. }
        | GeoInstr::TransformDirection { .. }
        | GeoInstr::ProjectPoint { .. }
        | GeoInstr::AlignEulerToVector { .. }
        | GeoInstr::RotateEuler { .. }
        | GeoInstr::RotationToAxisAngle {
            want_angle: false, ..
        }
        | GeoInstr::Blackbody { .. }
        | GeoInstr::RadialTiling {
            output: RadialTilingOut::SegmentCoordinates,
            ..
        } => Some(RustValKind::Vec3),
        GeoInstr::AlignRotationToVector { .. }
        | GeoInstr::AxesToRotation { .. }
        | GeoInstr::MixRotation { .. }
        | GeoInstr::RotateRotation { .. }
        | GeoInstr::EulerToRotation { .. }
        | GeoInstr::AxisAngleToRotation { .. }
        | GeoInstr::InstanceRotation
        | GeoInstr::InvertRotation { .. }
        | GeoInstr::SeparateTransform {
            output: SeparateTransformOut::Rotation,
            ..
        }
        | GeoInstr::QuaternionToRotation { .. } => Some(RustValKind::Quat),
        GeoInstr::ConstMat4(_)
        | GeoInstr::MatrixParam { .. }
        | GeoInstr::CombineMatrix(_)
        | GeoInstr::CombineTransform { .. }
        | GeoInstr::MatrixMultiply { .. }
        | GeoInstr::InvertMatrix {
            want_invertible: false,
            ..
        }
        | GeoInstr::TransposeMatrix(_)
        | GeoInstr::MatrixSvd {
            output: MatrixSvdOut::U | MatrixSvdOut::V,
            ..
        } => Some(RustValKind::Mat4),
        GeoInstr::CombineXyz { alpha: Some(_), .. } | GeoInstr::ColorParam { .. } => {
            Some(RustValKind::Color)
        }
        _ => None,
    }
}

pub(crate) fn coerce_expr(expr: &str, actual: RustValKind, target: RustValKind) -> String {
    if actual == target {
        return expr.to_string();
    }
    match target {
        RustValKind::Dyn => match actual {
            RustValKind::Float => format!("DynamicVal::Float({expr})"),
            RustValKind::Int => format!("DynamicVal::Int({expr})"),
            RustValKind::Bool => format!("DynamicVal::Bool({expr})"),
            RustValKind::Vec3 => format!("DynamicVal::Vec3({expr})"),
            RustValKind::Color => format!("DynamicVal::Color(({expr}).to_array())"),
            RustValKind::Quat => format!("DynamicVal::Rotation({expr})"),
            RustValKind::Geo => format!("DynamicVal::Geometry({expr})"),
            RustValKind::Mat4 => format!("DynamicVal::Matrix({expr})"),
            RustValKind::Dyn => expr.to_string(),
        },
        RustValKind::Float => match actual {
            RustValKind::Dyn => format!("({expr}).as_f32()"),
            RustValKind::Int => format!("(({expr}) as f32)"),
            RustValKind::Bool => format!("(if {expr} {{ 1.0_f32 }} else {{ 0.0_f32 }})"),
            RustValKind::Vec3 => format!("(({expr}).element_sum() / 3.0_f32)"),
            RustValKind::Color => {
                format!("({expr}).truncate().dot(Vec3::new(0.2126, 0.7152, 0.0722))")
            }
            RustValKind::Quat => format!("({expr}).x"),
            RustValKind::Mat4 => format!("({expr}).x_axis.x"),
            _ => expr.to_string(),
        },
        RustValKind::Int => match actual {
            RustValKind::Dyn => format!("({expr}).as_i32()"),
            RustValKind::Float => format!("(({expr}) as i32)"),
            RustValKind::Bool => format!("i32::from({expr})"),
            RustValKind::Vec3 => format!("((({expr}).element_sum() / 3.0_f32) as i32)"),
            RustValKind::Color => {
                format!("(({expr}).truncate().dot(Vec3::new(0.2126, 0.7152, 0.0722)) as i32)")
            }
            RustValKind::Quat => format!("(({expr}).x as i32)"),
            RustValKind::Mat4 => format!("(({expr}).x_axis.x as i32)"),
            _ => expr.to_string(),
        },
        RustValKind::Bool => match actual {
            RustValKind::Dyn => format!("({expr}).as_bool()"),
            RustValKind::Float => format!("(({expr}) > 0.0_f32)"),
            RustValKind::Int => format!("(({expr}) != 0)"),
            RustValKind::Vec3 => format!("(({expr}).length_squared() > 0.0_f32)"),
            RustValKind::Color => {
                format!("(({expr}).truncate().dot(Vec3::new(0.2126, 0.7152, 0.0722)) > 0.0_f32)")
            }
            RustValKind::Quat | RustValKind::Mat4 => "true".to_string(),
            _ => expr.to_string(),
        },
        RustValKind::Vec3 => match actual {
            RustValKind::Dyn => format!("({expr}).as_vec3()"),
            RustValKind::Float => format!("Vec3::splat({expr})"),
            RustValKind::Int => format!("Vec3::splat(({expr}) as f32)"),
            RustValKind::Bool => {
                format!("Vec3::splat(if {expr} {{ 1.0_f32 }} else {{ 0.0_f32 }})")
            }
            RustValKind::Color => format!("({expr}).truncate()"),
            RustValKind::Quat => format!("quat_to_euler_xyz({expr})"),
            RustValKind::Mat4 => format!("({expr}).w_axis.truncate()"),
            _ => expr.to_string(),
        },
        RustValKind::Color => match actual {
            RustValKind::Dyn => format!("Vec4::from_array(({expr}).as_color())"),
            other => format!(
                "({}).extend(1.0_f32)",
                coerce_expr(expr, other, RustValKind::Vec3)
            ),
        },
        RustValKind::Quat => match actual {
            RustValKind::Dyn => format!("({expr}).as_quat()"),
            RustValKind::Vec3 => format!("euler_xyz_to_quat({expr})"),
            RustValKind::Color => format!("euler_xyz_to_quat(({expr}).truncate())"),
            RustValKind::Mat4 => format!("separate_transform({expr}).1"),
            _ => "Quat::IDENTITY".to_string(),
        },
        RustValKind::Geo => match actual {
            RustValKind::Dyn => format!("({expr}).as_geo()"),
            _ => expr.to_string(),
        },
        RustValKind::Mat4 => match actual {
            RustValKind::Mat4 => expr.to_string(),
            RustValKind::Dyn => format!("({expr}).as_mat4()"),
            _ => "Mat4::IDENTITY".to_string(),
        },
    }
}

/// Emits the `<Pascal>CreationCache` struct holding all `GeoData` registers across the
/// `CpuCreation` -> `DynamicPose` SSA cut.
pub fn emit_creation_cache_struct(bundle: &CompiledAssetBundle, pascal: &str) -> String {
    let mut fields = String::new();
    for &b_reg in &bundle.boundary_geo_regs {
        let _ = writeln!(
            fields,
            "    /// Geometry carried from creation into dynamic evaluation.\n    pub reg_{}: Arc<GeoData>,",
            b_reg.0
        );
    }
    format!(
        "/// Reusable upstream geometry for this asset instance.\n#[derive(Clone, Debug)]\npub struct {pascal}CreationCache {{\n{fields}}}\n"
    )
}

/// Emits the body of `CompiledNodeAsset::evaluate_creation(&self, ctx: &StaticAssetContext)`.
pub fn emit_evaluate_creation_body(bundle: &CompiledAssetBundle, pascal: &str) -> String {
    let kinds = infer_register_kinds(&bundle.geo_ssa);
    let mut out = String::from(
        "        bevy_blender_nodes::core::domain::mesh_topology::bump_eval_epoch();\n        let empty_data = GeoData::default();\n        let empty_geo = FieldCtx::new(&empty_data);\n",
    );
    emit_ssa_region(
        &mut out,
        bundle,
        &kinds,
        &bundle.creation_stage_regs,
        &BTreeSet::new(),
        false,
    );
    let _ = writeln!(out, "        {pascal}CreationCache {{");
    for &b_reg in &bundle.boundary_geo_regs {
        let _ = writeln!(out, "            reg_{0}: reg_{0},", b_reg.0);
    }
    let _ = writeln!(out, "        }}");
    out
}

/// Emits the body of `CompiledNodeAsset::evaluate_dynamic(&self, cache, dynamic, ctx)`.
pub fn emit_evaluate_dynamic_body(bundle: &CompiledAssetBundle) -> String {
    let kinds = infer_register_kinds(&bundle.geo_ssa);
    let mut out = String::from(
        "        bevy_blender_nodes::core::domain::mesh_topology::bump_eval_epoch();\n        let empty_data = GeoData::default();\n        let empty_geo = FieldCtx::new(&empty_data);\n",
    );
    let mut prebound = BTreeSet::new();
    for &b_reg in &bundle.boundary_geo_regs {
        let _ = writeln!(
            out,
            "        let reg_{0} = Arc::clone(&cache.reg_{0});",
            b_reg.0
        );
        prebound.insert(b_reg);
    }
    if !bundle.dynamic_stage_regs.is_empty() {
        emit_ssa_region(
            &mut out,
            bundle,
            &kinds,
            &bundle.dynamic_stage_regs,
            &prebound,
            true,
        );
    }
    let final_idx = bundle.cpu_final_output.0;
    let _ = writeln!(
        out,
        "        let param_lookup = |name: &str| -> f32 {{ self.lookup_param(dynamic, name) }};"
    );
    let tangent_mask: Vec<_> = bundle
        .materials
        .iter()
        .map(CompiledMaterialEntry::requires_tangents)
        .collect();
    let _ = writeln!(
        out,
        "        ctx.assemble_scene_output_with_tangent_mask(Arc::clone(&reg_{final_idx}), &param_lookup, Self::MORPH_TARGET_NAMES, &{tangent_mask:?})"
    );
    out
}

pub(crate) fn emit_ssa_region(
    out: &mut String,
    bundle: &CompiledAssetBundle,
    kinds: &[RustValKind],
    region_regs: &BTreeSet<GeoReg>,
    prebound: &BTreeSet<GeoReg>,
    has_dynamic_struct: bool,
) {
    // Identify registers owned inside zone loop bodies so they are emitted inside their loop:
    let repeat_owned = crate::geo_lower::zones_vol::collect_owned_body_regs(
        &bundle.geo_ssa,
        region_regs.iter().copied(),
    );

    for &r in region_regs {
        if prebound.contains(&r) || repeat_owned.contains(&r) {
            continue;
        }
        emit_single_ssa_instr(out, bundle, kinds, r, has_dynamic_struct);
    }
}

fn emit_single_ssa_instr(
    out: &mut String,
    bundle: &CompiledAssetBundle,
    kinds: &[RustValKind],
    r: GeoReg,
    has_dynamic: bool,
) {
    let Some(instr) = bundle.geo_ssa.instructions.get(r.0 as usize) else {
        return;
    };
    let kind = kinds[r.0 as usize];
    if kind == RustValKind::Geo {
        emit_geo_instr_rust(out, bundle, kinds, r, instr, has_dynamic);
        // Mirrors the interpreter: caches stop trusting table addresses after each step.
        out.push_str(
            "        bevy_blender_nodes::core::domain::mesh_topology::bump_geometry_step();\n",
        );
    } else {
        emit_field_instr_rust(out, bundle, kinds, r, kind, instr, has_dynamic);
    }
}

pub(crate) fn call_field_as(
    reg: GeoReg,
    kinds: &[RustValKind],
    target: RustValKind,
    geo_var: &str,
    dom_expr: &str,
    idx_expr: &str,
) -> String {
    let raw = format!("reg_{}({geo_var}, {dom_expr}, {idx_expr})", reg.0);
    coerce_expr(&raw, kinds[reg.0 as usize], target)
}

pub(crate) fn call_scalar_as(reg: GeoReg, kinds: &[RustValKind], target: RustValKind) -> String {
    call_field_as(reg, kinds, target, "&empty_geo", "AttrDomainIr::Point", "0")
}

pub(crate) fn domain_tokens(d: AttrDomainIr) -> &'static str {
    match d {
        AttrDomainIr::Point => "AttrDomainIr::Point",
        AttrDomainIr::Edge => "AttrDomainIr::Edge",
        AttrDomainIr::Face => "AttrDomainIr::Face",
        AttrDomainIr::Corner => "AttrDomainIr::Corner",
        AttrDomainIr::Instance => "AttrDomainIr::Instance",
        AttrDomainIr::Curve => "AttrDomainIr::Curve",
    }
}

fn emit_geo_instr_rust(
    out: &mut String,
    bundle: &CompiledAssetBundle,
    kinds: &[RustValKind],
    r: GeoReg,
    instr: &GeoInstr,
    has_dynamic: bool,
) {
    let id = r.0;
    if let GeoInstr::ZonesVol(zv) = instr {
        crate::geo_lower::zones_vol::emit_rust_geo_instr(out, bundle, kinds, r, zv, has_dynamic);
        return;
    }
    if let GeoInstr::RepeatZone {
        iterations,
        init_geo,
        body_start,
        body_out_geo,
        ..
    } = instr
    {
        let iters = call_scalar_as(*iterations, kinds, RustValKind::Int);
        let init = init_geo.0;
        let bstart = body_start.0;
        let biter = bstart + 1;
        let bout = body_out_geo.0;
        let _ = writeln!(out, "        let reg_{id}: Arc<GeoData> = {{");
        let _ = writeln!(out, "            let iters = ({iters}).clamp(0, 1024);");
        let _ = writeln!(
            out,
            "            let mut cur_geo = Arc::clone(&reg_{init});"
        );
        let _ = writeln!(out, "            for step in 0..iters {{");
        let _ = writeln!(
            out,
            "                bevy_blender_nodes::core::domain::mesh_topology::bump_eval_epoch();"
        );
        let _ = writeln!(
            out,
            "                let reg_{bstart}: Arc<GeoData> = cur_geo;"
        );
        let _ = writeln!(
            out,
            "                let reg_{biter} = |_g: &FieldCtx<'_>, _dom: AttrDomainIr, _i: usize| -> i32 {{ step }};"
        );
        for sub_i in (bstart + 2)..=bout {
            emit_single_ssa_instr(out, bundle, kinds, GeoReg(sub_i), has_dynamic);
        }
        let _ = writeln!(out, "                cur_geo = reg_{bout};");
        let _ = writeln!(out, "            }}");
        let _ = writeln!(out, "            cur_geo");
        let _ = writeln!(out, "        }};");
        return;
    }

    let expr = if let Some(s) = emit_geo_io_or_attr_expr(kinds, instr) {
        s
    } else if let Some(s) = emit_geo_mesh_expr(kinds, instr) {
        s
    } else {
        emit_geo_curve_or_instance_expr(kinds, instr)
    };
    let _ = writeln!(out, "        let reg_{id}: Arc<GeoData> = {expr};");
}

fn emit_geo_io_or_attr_expr(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    match instr {
        GeoInstr::InputGeometry => Some("ctx.input_geo()".to_string()),
        GeoInstr::EditableGeometry { geo } => Some(format!(
            "Arc::new((*reg_{}).clone().editable_instances(&ctx.collections, &ctx.referenced_meshes))",
            geo.0
        )),
        GeoInstr::ObjectInfoGeometry {
            object_name,
            relative_transform,
        } => {
            let object = format!("ctx.object_geo({object_name:?})");
            Some(relative_transform.map_or_else(
                || object.clone(),
                |matrix| {
                    format!("Arc::new(Arc::unwrap_or_clone({object}).in_object_space({matrix:?}))")
                },
            ))
        }
        GeoInstr::CollectionInfo {
            collection_name,
            separate_children,
        } => Some(format!(
            "Arc::new(ctx.collection_instances({collection_name:?},{separate_children}))"
        )),
        GeoInstr::SwitchGeometry {
            cond,
            if_false,
            if_true,
        } => {
            let c = call_scalar_as(*cond, kinds, RustValKind::Bool);
            Some(format!(
                "if {c} {{ Arc::clone(&reg_{}) }} else {{ Arc::clone(&reg_{}) }}",
                if_true.0, if_false.0
            ))
        }
        GeoInstr::IndexSwitchGeometry { index, branches } => {
            let idx = call_scalar_as(*index, kinds, RustValKind::Int);
            if branches.is_empty() {
                Some("Arc::new(GeoData::default())".to_string())
            } else {
                let list: Vec<String> = branches
                    .iter()
                    .map(|b| format!("Arc::clone(&reg_{})", b.0))
                    .collect();
                Some(format!(
                    "{{ let opts = [{}]; opts.get(({idx}) as usize).cloned().unwrap_or_default() }}",
                    list.join(", ")
                ))
            }
        }
        GeoInstr::GeometryToInstance { inputs } => {
            let refs = inputs
                .iter()
                .map(|r| format!("Arc::clone(&reg_{})", r.0))
                .collect::<Vec<_>>()
                .join(", ");
            Some(format!(
                "Arc::new(GeoData::geometry_to_instances([{refs}]))"
            ))
        }
        GeoInstr::JoinGeometry { inputs } => {
            if inputs.is_empty() {
                return Some("Arc::new(GeoData::default())".to_string());
            }
            let parts: Vec<String> = inputs
                .iter()
                .map(|r| format!("reg_{}.as_ref()", r.0))
                .collect();
            Some(format!(
                "Arc::new(GeoData::join::<&GeoData>(&[{}]))",
                parts.join(", ")
            ))
        }
        GeoInstr::BoundingBoxMesh { geo, use_radius } => {
            let radius = call_scalar_as(*use_radius, kinds, RustValKind::Bool);
            Some(format!(
                "Arc::new(reg_{}.bounding_box_with_radius({radius}).0)",
                geo.0
            ))
        }
        _ => emit_attribute_expr(kinds, instr),
    }
}

fn emit_attribute_expr(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    match instr {
        GeoInstr::StoreNamedAttribute {
            geo,
            domain,
            selection,
            name,
            value,
            ty,
        } => {
            let dom = domain_tokens(*domain);
            let g = geo.0;
            let sel_check = selection.map_or_else(
                || "true".to_string(),
                |sr| call_field_as(sr, kinds, RustValKind::Bool, "&base", dom, "k"),
            );
            let (col_ctor, val_call, fallback) =
                attribute_column_tokens(kinds, *ty, *value, name, dom);
            Some(format!(
                "Arc::new((*reg_{g}).clone().map_components_on({dom}, |base| {{ let n = base.attribute_domain_len({dom}); let col = {col_ctor}((0..n).map(|k| if {sel_check} {{ {val_call} }} else {{ {fallback} }}).collect()); base.store_attribute_on({dom}, {name:?}, col) }}))"
            ))
        }
        GeoInstr::RemoveNamedAttribute {
            geo,
            name,
            wildcard,
        } => Some(format!(
            "Arc::new((*reg_{}).clone().remove_attribute_pattern({name:?}, {wildcard}))",
            geo.0
        )),
        GeoInstr::RenameAttribute {
            geo,
            mode,
            old_name,
            new_name,
            overwrite,
        } => {
            let mode_tok = match mode {
                RenameAttrMode::Single => "RenameAttrMode::Single",
                RenameAttrMode::Prefix => "RenameAttrMode::Prefix",
            };
            let ow = call_scalar_as(*overwrite, kinds, RustValKind::Bool);
            Some(format!(
                "Arc::new((*reg_{}).clone().rename_attribute({mode_tok}, {old_name:?}, {new_name:?}, {ow}))",
                geo.0
            ))
        }
        GeoInstr::TransferAttributes {
            target,
            source,
            mode,
            patterns,
            exclude_names,
            target_ids,
            source_ids,
        } => Some(emit_transfer_attributes_expr(
            kinds,
            *target,
            *source,
            *mode,
            patterns,
            *exclude_names,
            target_ids,
            source_ids,
        )),
        GeoInstr::SetId { geo, selection, id } => {
            let g = geo.0;
            let sel = selection.map_or_else(
                || "true".to_string(),
                |sr| call_field_as(sr, kinds, RustValKind::Bool, "cur", "dom", "i"),
            );
            let id_expr = id.map_or_else(
                || "(i as i32)".to_string(),
                |ir| call_field_as(ir, kinds, RustValKind::Int, "cur", "dom", "i"),
            );
            Some(format!(
                "Arc::new((*reg_{g}).clone().set_id(|cur, dom, i| {sel}, |cur, dom, i| {id_expr}))"
            ))
        }
        GeoInstr::ReplaceMaterial {
            geo,
            old_index,
            new_index,
        } => Some(format!(
            "Arc::new((*reg_{}).clone().replace_material({old_index:?}, {new_index}_u16))",
            geo.0
        )),
        _ => None,
    }
}

/// Column constructor, per-element value and untouched-element fallback for an attribute store.
fn attribute_column_tokens(
    kinds: &[RustValKind],
    ty: AttrStorageType,
    value: GeoReg,
    name: &str,
    dom: &str,
) -> (&'static str, String, String) {
    match ty {
        AttrStorageType::Float => (
            "AttrColumn::Float",
            call_field_as(value, kinds, RustValKind::Float, "&base", dom, "k"),
            format!("base.attr_on_domain({dom}, {name:?}, k).as_f32()"),
        ),
        AttrStorageType::Int => (
            "AttrColumn::Int",
            call_field_as(value, kinds, RustValKind::Int, "&base", dom, "k"),
            format!("base.attr_on_domain({dom}, {name:?}, k).as_i32()"),
        ),
        AttrStorageType::Bool => (
            "AttrColumn::Bool",
            call_field_as(value, kinds, RustValKind::Bool, "&base", dom, "k"),
            format!("base.attr_on_domain({dom}, {name:?}, k).as_bool()"),
        ),
        AttrStorageType::Vec3 => (
            "AttrColumn::Vec3",
            call_field_as(value, kinds, RustValKind::Vec3, "&base", dom, "k"),
            format!("base.attr_on_domain({dom}, {name:?}, k).as_vec3()"),
        ),
        AttrStorageType::Color => (
            "AttrColumn::Color",
            format!(
                "({}).to_array()",
                call_field_as(value, kinds, RustValKind::Color, "&base", dom, "k")
            ),
            format!("base.attr_on_domain({dom}, {name:?}, k).as_color().to_array()"),
        ),
        AttrStorageType::Quat => (
            "AttrColumn::Quat",
            call_field_as(value, kinds, RustValKind::Quat, "&base", dom, "k"),
            format!("base.attr_on_domain({dom}, {name:?}, k).as_quat()"),
        ),
        AttrStorageType::Mat4 => (
            "AttrColumn::Mat4",
            call_field_as(value, kinds, RustValKind::Mat4, "&base", dom, "k"),
            format!("base.attr_on_domain({dom}, {name:?}, k).as_mat4()"),
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_transfer_attributes_expr(
    kinds: &[RustValKind],
    target: GeoReg,
    source: GeoReg,
    mode: TransferPatternMode,
    patterns: &TransferPatternsSource,
    exclude_names: GeoReg,
    target_ids: &[Option<GeoReg>; 6],
    source_ids: &[Option<GeoReg>; 6],
) -> String {
    let domains = [
        AttrDomainIr::Point,
        AttrDomainIr::Edge,
        AttrDomainIr::Face,
        AttrDomainIr::Corner,
        AttrDomainIr::Curve,
        AttrDomainIr::Instance,
    ];
    let mode_tok = match mode {
        TransferPatternMode::Exact => "TransferPatternMode::Exact",
        TransferPatternMode::Wildcard => "TransferPatternMode::Wildcard",
    };
    let excl = call_scalar_as(exclude_names, kinds, RustValKind::Bool);
    let mut body = String::from("{ ");
    match patterns {
        TransferPatternsSource::Static(list) => {
            let elems: Vec<String> = list.iter().map(|s| format!("{s:?}.to_owned()")).collect();
            let _ = write!(body, "let pats: Vec<String> = vec![{}]; ", elems.join(", "));
        }
        TransferPatternsSource::FromGeoNames { geo, filter } => {
            let f_dt = match &filter.data_type {
                Some(s) => format!("Some({s:?}.to_owned())"),
                None => "None".to_owned(),
            };
            let f_dom = match filter.domain {
                Some(d) => format!("Some({})", domain_tokens(d)),
                None => "None".to_owned(),
            };
            let _ = write!(
                body,
                "let filter = AttributeFilterSpec {{ filter_data_type: {}, data_type: {f_dt}, filter_domain: {}, domain: {f_dom} }}; let pats = reg_{}.attribute_names(&filter); ",
                filter.filter_data_type, filter.filter_domain, geo.0
            );
        }
    }
    let mut pairs = Vec::with_capacity(6);
    for (idx, dom) in domains.iter().enumerate() {
        let dom_t = domain_tokens(*dom);
        let t_slice = if let Some(tid) = target_ids[idx] {
            let call = call_field_as(
                tid,
                kinds,
                RustValKind::Int,
                &format!("&reg_{}", target.0),
                dom_t,
                "k",
            );
            let _ = write!(
                body,
                "let tid_{idx}: Vec<i32> = (0..reg_{}.domain_len({dom_t})).map(|k| {call}).collect(); ",
                target.0
            );
            format!("Some(tid_{idx}.as_slice())")
        } else {
            "None".to_owned()
        };
        let s_slice = if let Some(sid) = source_ids[idx] {
            let call = call_field_as(
                sid,
                kinds,
                RustValKind::Int,
                &format!("&reg_{}", source.0),
                dom_t,
                "k",
            );
            let _ = write!(
                body,
                "let sid_{idx}: Vec<i32> = (0..reg_{}.domain_len({dom_t})).map(|k| {call}).collect(); ",
                source.0
            );
            format!("Some(sid_{idx}.as_slice())")
        } else {
            "None".to_owned()
        };
        pairs.push(format!(
            "TransferDomainIds {{ target_ids: {t_slice}, source_ids: {s_slice} }}"
        ));
    }
    let _ = write!(
        body,
        "Arc::new((*reg_{}).clone().transfer_attributes(&reg_{}, {mode_tok}, &pats, {excl}, &[{}])) }}",
        target.0,
        source.0,
        pairs.join(", ")
    );
    body
}

fn emit_geo_mesh_expr(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    match instr {
        GeoInstr::SetPosition {
            geo,
            selection,
            position,
            offset,
        } => {
            let fields = |domain: &str, current: &str| {
                let field = |r, ty| call_field_as(r, kinds, ty, "g", domain, "k");
                let sel =
                    selection.map_or_else(|| "true".to_string(), |r| field(r, RustValKind::Bool));
                let pos =
                    position.map_or_else(|| current.to_string(), |r| field(r, RustValKind::Vec3));
                let off = offset
                    .map_or_else(|| "Vec3::ZERO".to_string(), |r| field(r, RustValKind::Vec3));
                (sel, format!("({pos}) + ({off})"))
            };
            let point = "g.domain_position(AttrDomainIr::Point, k)";
            let (sel, moved) = fields("AttrDomainIr::Point", point);
            let (inst_sel, inst_moved) = fields(
                "AttrDomainIr::Instance",
                "g.instance_origin(k, &ctx.collections)",
            );
            Some(format!(
                "Arc::new((*reg_{}).clone().set_position_with_fields(|g, k| if {sel} {{ {moved} }} else {{ {point} }}).set_instance_positions(&ctx.collections, |g, k| ({inst_sel}).then(|| {inst_moved})))",
                geo.0
            ))
        }
        GeoInstr::TransformGeometry {
            geo,
            translation,
            rotation,
            scale,
        } => Some(format!(
            "Arc::new((*reg_{}).clone().transform_geometry({}, {}, {}))",
            geo.0,
            call_scalar_as(*translation, kinds, RustValKind::Vec3),
            call_scalar_as(*rotation, kinds, RustValKind::Vec3),
            call_scalar_as(*scale, kinds, RustValKind::Vec3),
        )),
        GeoInstr::TransformGeometryMatrix { mesh, transform } => Some(format!(
            "Arc::new((*reg_{}).clone().transform_geometry_mat4({}))",
            mesh.0,
            call_scalar_as(*transform, kinds, RustValKind::Mat4),
        )),
        _ => emit_element_expr(kinds, instr),
    }
}

fn emit_element_expr(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    match instr {
        GeoInstr::SortElements {
            geo,
            domain,
            selection,
            group,
            weight,
        } => {
            let dom = domain_tokens(*domain);
            let field = |r, ty| call_field_as(r, kinds, ty, "g", dom, "k");
            let select =
                selection.map_or_else(|| "true".to_string(), |r| field(r, RustValKind::Bool));
            let group = field(*group, RustValKind::Int);
            let weight = field(*weight, RustValKind::Float);
            Some(format!(
                "Arc::new((*reg_{}).clone().sort_elements({dom}, |g, k| ({select}).then(|| ({group}, {weight}))))",
                geo.0
            ))
        }
        GeoInstr::DuplicateElements {
            geo,
            domain,
            selection,
            amount,
            index_name,
        } => {
            let dom = domain_tokens(*domain);
            let select = selection.map_or_else(
                || "true".to_string(),
                |r| call_field_as(r, kinds, RustValKind::Bool, "g", dom, "k"),
            );
            let count = call_field_as(*amount, kinds, RustValKind::Int, "g", dom, "k");
            Some(format!(
                "Arc::new((*reg_{}).clone().duplicate_elements({dom}, {index_name:?}, |g, k| if {select} {{ Some({count}) }} else {{ None }}))",
                geo.0
            ))
        }
        GeoInstr::DeleteGeometry {
            geo,
            domain,
            mode,
            selection,
        } => {
            let dom = domain_tokens(*domain);
            let mode_tok = match mode {
                DeleteMode::All => "DeleteMode::All",
                DeleteMode::EdgeFace => "DeleteMode::EdgeFace",
                DeleteMode::OnlyFace => "DeleteMode::OnlyFace",
            };
            let sel = call_field_as(*selection, kinds, RustValKind::Bool, "snap", dom, "k");
            Some(format!(
                "Arc::new((*reg_{0}).clone().delete_geometry({dom}, {mode_tok}, |snap, k| {sel}))",
                geo.0
            ))
        }
        GeoInstr::SeparateGeometry {
            geo,
            domain,
            selection,
            inverted,
        } => {
            let dom = domain_tokens(*domain);
            let sel = call_field_as(*selection, kinds, RustValKind::Bool, "snap", dom, "k");
            let side = usize::from(*inverted);
            Some(format!(
                "Arc::new(reg_{0}.separate_geometry({dom}, |snap, k| {sel}).{side})",
                geo.0
            ))
        }
        _ => emit_geo_mesh_primitive_expr(kinds, instr)
            .or_else(|| emit_geo_mesh_topology_op_expr(kinds, instr)),
    }
}

/// Element counts of the geometry `snap`, whose fields an instruction evaluates before it edits
/// that geometry. Evaluating them first lets the instruction take the geometry over uncopied.
const FACES: &str = "snap.points.face_count()";
const INSTANCES: &str = "snap.instances.len()";

fn face_field(reg: GeoReg, kinds: &[RustValKind], ty: RustValKind) -> String {
    call_field_as(reg, kinds, ty, "&snap", "AttrDomainIr::Face", "f")
}

fn instance_field(reg: GeoReg, kinds: &[RustValKind], ty: RustValKind) -> String {
    call_field_as(reg, kinds, ty, "&snap", "AttrDomainIr::Instance", "k")
}

fn realization_depth(
    kinds: &[RustValKind],
    selection: Option<GeoReg>,
    realize_all: Option<GeoReg>,
    depth: Option<GeoReg>,
) -> String {
    let mut levels = depth.map_or_else(
        || "None".to_string(),
        |d| format!("Some({})", instance_field(d, kinds, RustValKind::Int)),
    );
    if let Some(all) = realize_all {
        let test = instance_field(all, kinds, RustValKind::Bool);
        levels = format!("if {test} {{ None }} else {{ {levels} }}");
    }
    if let Some(sel) = selection {
        let test = instance_field(sel, kinds, RustValKind::Bool);
        levels = format!("if {test} {{ {levels} }} else {{ Some(0) }}");
    }
    levels
}

fn point_field(reg: GeoReg, kinds: &[RustValKind], ty: RustValKind) -> String {
    call_field_as(reg, kinds, ty, "pts_g", "AttrDomainIr::Point", "k")
}

fn emit_geo_mesh_primitive_expr(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    let scalar = |reg, kind| call_scalar_as(reg, kinds, kind);
    match instr {
        GeoInstr::MeshCube { size, vx, vy, vz } => Some(format!(
            "Arc::new(mesh_cube({}, ({}).max(2) as u32, ({}).max(2) as u32, ({}).max(2) as u32))",
            scalar(*size, RustValKind::Vec3),
            scalar(*vx, RustValKind::Int),
            scalar(*vy, RustValKind::Int),
            scalar(*vz, RustValKind::Int),
        )),
        GeoInstr::MeshGrid {
            size_x,
            size_y,
            vx,
            vy,
        } => Some(format!(
            "Arc::new(mesh_grid({}, {}, ({}).max(1) as u32, ({}).max(1) as u32))",
            scalar(*size_x, RustValKind::Float),
            scalar(*size_y, RustValKind::Float),
            scalar(*vx, RustValKind::Int),
            scalar(*vy, RustValKind::Int),
        )),
        other => emit_radial_mesh_primitive(kinds, other),
    }
}

fn emit_radial_mesh_primitive(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    let scalar = |reg, kind| call_scalar_as(reg, kinds, kind);
    match instr {
        GeoInstr::MeshCylinder {
            vertices,
            side_segments,
            radius,
            depth,
        } => Some(format!(
            "Arc::new(mesh_cylinder(({}).max(3) as u32, ({}).max(1) as u32, {}, {}))",
            scalar(*vertices, RustValKind::Int),
            scalar(*side_segments, RustValKind::Int),
            scalar(*radius, RustValKind::Float),
            scalar(*depth, RustValKind::Float),
        )),
        GeoInstr::MeshCone {
            vertices,
            side_segments,
            radius_top,
            radius_bottom,
            depth,
        } => Some(format!(
            "Arc::new(mesh_cone(({}).max(3) as u32, ({}).max(1) as u32, {}, {}, {}))",
            scalar(*vertices, RustValKind::Int),
            scalar(*side_segments, RustValKind::Int),
            scalar(*radius_top, RustValKind::Float),
            scalar(*radius_bottom, RustValKind::Float),
            scalar(*depth, RustValKind::Float),
        )),
        GeoInstr::MeshUvSphere {
            segments,
            rings,
            radius,
        } => Some(format!(
            "Arc::new(mesh_uv_sphere(({}).max(3) as u32, ({}).max(2) as u32, {}))",
            scalar(*segments, RustValKind::Int),
            scalar(*rings, RustValKind::Int),
            scalar(*radius, RustValKind::Float),
        )),
        GeoInstr::MeshIcoSphere {
            radius,
            subdivisions,
        } => Some(format!(
            "Arc::new(mesh_ico_sphere({}, ({}).clamp(1, 5) as u32))",
            scalar(*radius, RustValKind::Float),
            scalar(*subdivisions, RustValKind::Int),
        )),
        GeoInstr::MeshCircle {
            vertices,
            radius,
            fill_type,
        } => {
            let ft = match fill_type {
                CircleFillType::None => "CircleFillType::None",
                CircleFillType::Ngon => "CircleFillType::Ngon",
                CircleFillType::TriangleFan => "CircleFillType::TriangleFan",
            };
            Some(format!(
                "Arc::new(mesh_circle(({}).max(3) as u32, {}, {ft}))",
                scalar(*vertices, RustValKind::Int),
                scalar(*radius, RustValKind::Float),
            ))
        }
        GeoInstr::MeshLine {
            count,
            start_location,
            offset,
            end_points,
        } => {
            let cnt = scalar(*count, RustValKind::Int);
            let st = scalar(*start_location, RustValKind::Vec3);
            let off = scalar(*offset, RustValKind::Vec3);
            if *end_points {
                Some(format!(
                    "{{ let c = ({cnt}).max(1) as u32; let s = {st}; let o = {off}; let step = if c > 1 {{ (o - s) / ((c - 1) as f32) }} else {{ Vec3::ZERO }}; Arc::new(mesh_line(c, s, step)) }}"
                ))
            } else {
                Some(format!(
                    "Arc::new(mesh_line(({cnt}).max(1) as u32, {st}, {off}))"
                ))
            }
        }
        _ => None,
    }
}

fn face_selection(reg: Option<GeoReg>, kinds: &[RustValKind]) -> String {
    reg.map_or_else(
        || "true".into(),
        |field| face_field(field, kinds, RustValKind::Bool),
    )
}

fn emit_geo_mesh_topology_op_expr(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    match instr {
        GeoInstr::ExtrudeMeshFaces {
            mesh,
            selection,
            offset,
            offset_scale,
        } => {
            let sel = face_selection(*selection, kinds);
            let direction = offset.map_or_else(
                || "normal".into(),
                |reg| face_field(reg, kinds, RustValKind::Vec3),
            );
            let scale = face_field(*offset_scale, kinds, RustValKind::Float);
            Some(format!(
                "{{ let snap = Arc::clone(&reg_{0}); Arc::new(bevy_blender_nodes::core::primitives::extrude_faces_with_offset((*reg_{0}).clone(), |f, _| {sel}, |f, normal| ({direction}) * ({scale})).0) }}",
                mesh.0
            ))
        }
        GeoInstr::ScaleElements {
            mesh,
            edges,
            selection,
            scale,
            center,
            axis,
        } => {
            let (domain, dom) = if *edges {
                ("Edge", "AttrDomainIr::Edge")
            } else {
                ("Face", "AttrDomainIr::Face")
            };
            let field = |reg, ty| call_field_as(reg, kinds, ty, "&snap", dom, "f");
            let sel = selection.map_or_else(|| "true".to_string(), |r| field(r, RustValKind::Bool));
            let sc = field(*scale, RustValKind::Float);
            let optional = |reg: Option<GeoReg>| {
                reg.map_or_else(
                    || "None::<Vec3>".to_string(),
                    |r| format!("Some({})", field(r, RustValKind::Vec3)),
                )
            };
            let (center, axis) = (optional(*center), optional(*axis));
            Some(format!(
                "{{ let snap = Arc::clone(&reg_{0}); Arc::new(bevy_blender_nodes::core::scale_elements::scale_elements((*reg_{0}).clone(), bevy_blender_nodes::core::scale_elements::ScaleElementsDomain::{domain}, |f| {sel}, |f| {sc}, |f| {center}, |f| {axis})) }}",
                mesh.0
            ))
        }
        GeoInstr::SubdivideMesh { mesh, level } => Some(format!(
            "Arc::new(subdivide_mesh((*reg_{}).clone(), ({}).clamp(0, 6) as u32))",
            mesh.0,
            call_scalar_as(*level, kinds, RustValKind::Int),
        )),
        GeoInstr::TriangulateMesh {
            mesh,
            selection,
            method,
        } => {
            let sel = selection.map_or_else(
                || "true".to_string(),
                |r| face_field(r, kinds, RustValKind::Bool),
            );
            Some(format!(
                "{{ let snap = Arc::clone(&reg_{}); let picks: Vec<bool> = (0..{FACES}).map(|f| {sel}).collect(); Arc::new(Arc::unwrap_or_clone(snap).triangulate_quads(bevy_blender_nodes::core::QuadSplit::{method:?}, |f| picks[f])) }}",
                mesh.0
            ))
        }
        GeoInstr::FlipFaces { mesh, selection } => {
            let sel = face_selection(*selection, kinds);
            Some(format!(
                "{{ let snap = Arc::clone(&reg_{}); let picks: Vec<bool> = (0..{FACES}).map(|f| {sel}).collect(); Arc::new(flip_faces(Arc::unwrap_or_clone(snap), |f| picks[f])) }}",
                mesh.0
            ))
        }
        _ => emit_geo_mesh_merge_and_shading_expr(kinds, instr),
    }
}

/// Point merging, face shading/material and generic mesh operator expressions.
fn emit_geo_mesh_merge_and_shading_expr(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    match instr {
        GeoInstr::MergePoints {
            geo,
            selection,
            merge_id,
        } => {
            let Some(id_reg) = *merge_id else {
                return Some(format!("Arc::clone(&reg_{})", geo.0));
            };
            let sel = selection.map_or_else(
                || "true".to_string(),
                |sr| {
                    call_field_as(
                        sr,
                        kinds,
                        RustValKind::Bool,
                        "cur",
                        "AttrDomainIr::Point",
                        "i",
                    )
                },
            );
            let id_expr = call_field_as(
                id_reg,
                kinds,
                RustValKind::Int,
                "cur",
                "AttrDomainIr::Point",
                "i",
            );
            Some(format!(
                "Arc::new((*reg_{}).clone().merge_points(|cur, i| {sel}, |cur, i| {id_expr}))",
                geo.0,
            ))
        }
        GeoInstr::MergeByDistance {
            mesh,
            selection,
            mode,
            distance,
        } => {
            let sel = selection.map_or_else(
                || "true".to_string(),
                |sr| {
                    call_field_as(
                        sr,
                        kinds,
                        RustValKind::Bool,
                        "cur",
                        "AttrDomainIr::Point",
                        "i",
                    )
                },
            );
            let mode_tok = match mode {
                bevy_blender_nodes_core::MergeDistanceMode::All => "MergeDistanceMode::All",
                bevy_blender_nodes_core::MergeDistanceMode::Connected => {
                    "MergeDistanceMode::Connected"
                }
            };
            Some(format!(
                "Arc::new((*reg_{}).clone().merge_by_distance_with_mode({mode_tok}, {}, |cur, i| {sel}))",
                mesh.0,
                call_scalar_as(*distance, kinds, RustValKind::Float),
            ))
        }
        GeoInstr::SetShadeSmooth {
            mesh,
            selection,
            shade_smooth,
        } => {
            let sel = face_selection(*selection, kinds);
            let sm = face_field(*shade_smooth, kinds, RustValKind::Bool);
            Some(format!(
                "{{ let snap = Arc::clone(&reg_{}); let picks: Vec<Option<bool>> = (0..{FACES}).map(|f| ({sel}).then(|| {sm})).collect(); Arc::new(set_shade_smooth(Arc::unwrap_or_clone(snap), |f| picks[f].is_some(), |f| picks[f] == Some(true))) }}",
                mesh.0
            ))
        }
        GeoInstr::SetMaterialIndex {
            mesh,
            selection,
            material_index,
        } => {
            let sel = face_selection(*selection, kinds);
            let mi = face_field(*material_index, kinds, RustValKind::Int);
            Some(format!(
                "Arc::new((*reg_{}).clone().map_owned_real_geometry(|snap| {{ let picks: Vec<Option<u16>> = (0..{FACES}).map(|f| ({sel}).then(|| ({mi}).max(0) as u16)).collect(); set_material_index(snap, |f| picks[f].is_some(), |f| picks[f].unwrap_or_default()) }}))",
                mesh.0
            ))
        }
        GeoInstr::MeshOp(op) => Some(crate::geo_lower::mesh_ops::emit_mesh_op_expr(kinds, op)),
        GeoInstr::CurveNode(op) => crate::geo_lower::curve_nodes::emit_geo_expr(kinds, op),
        GeoInstr::InstanceNode(op) => crate::geo_lower::instance_nodes::emit_geo_expr(kinds, op),
        GeoInstr::VolumeOp(op) => Some(crate::geo_lower::volume_ops::emit(kinds, op)),
        _ => None,
    }
}

fn emit_geo_curve_or_instance_expr(kinds: &[RustValKind], instr: &GeoInstr) -> String {
    if let Some(s) = emit_geo_curve_expr(kinds, instr) {
        return s;
    }
    match instr {
        GeoInstr::SeparateComponents { geo, component } => format!(
            "Arc::new(reg_{}.component(bevy_blender_nodes::core::GeometryComponent::{component:?}))",
            geo.0
        ),
        GeoInstr::PointsToVertices { points, selection } => {
            let sel = selection.map_or_else(
                || "true".to_owned(),
                |r| call_field_as(r, kinds, RustValKind::Bool, "g", "AttrDomainIr::Point", "k"),
            );
            format!(
                "Arc::new(reg_{}.points_to_vertices_with_collections(&ctx.collections, |g, k| {sel}))",
                points.0
            )
        }
        GeoInstr::InstancesToPoints {
            instances,
            selection,
            position,
            radius,
        } => {
            let field = |r, ty| call_field_as(r, kinds, ty, "g", "AttrDomainIr::Instance", "k");
            let sel = selection.map_or_else(|| "true".to_owned(), |r| field(r, RustValKind::Bool));
            let pos = position.map_or_else(
                || "g.instances[k].origin_zup(&ctx.collections)".to_owned(),
                |r| field(r, RustValKind::Vec3),
            );
            let rad = field(*radius, RustValKind::Float);
            format!(
                "Arc::new(reg_{}.instances_to_points(|g,k| ({sel}).then(|| ({pos},{rad}))))",
                instances.0
            )
        }
        GeoInstr::SetPointRadius {
            points,
            selection,
            radius,
        } => {
            let field = |r, ty| call_field_as(r, kinds, ty, "g", "AttrDomainIr::Point", "k");
            let sel = selection.map_or_else(|| "true".to_owned(), |r| field(r, RustValKind::Bool));
            let rad = field(*radius, RustValKind::Float);
            format!(
                "Arc::new((*reg_{}).clone().set_point_radius(|g,k| ({sel}).then(|| {rad})))",
                points.0
            )
        }
        _ => emit_geo_point_source_expr(kinds, instr),
    }
}

/// Expressions that create point clouds from scratch or from mesh surfaces.
fn emit_geo_point_source_expr(kinds: &[RustValKind], instr: &GeoInstr) -> String {
    match instr {
        GeoInstr::PointsPrimitive {
            count,
            position,
            radius,
        } => {
            let cnt = call_scalar_as(*count, kinds, RustValKind::Int);
            let field = |r, ty| call_field_as(r, kinds, ty, "g", "AttrDomainIr::Point", "k");
            let pos = field(*position, RustValKind::Vec3);
            let rad = field(*radius, RustValKind::Float);
            format!("Arc::new(GeoData::from_point_fields({cnt}, |g, k| ({pos}, {rad})))")
        }
        GeoInstr::MeshToPoints {
            mesh,
            domain,
            selection,
            position,
            radius,
        } => {
            let dom = domain_tokens(*domain);
            let field = |r, ty| call_field_as(r, kinds, ty, "g", dom, "k");
            let sel = selection.map_or_else(|| "true".to_string(), |r| field(r, RustValKind::Bool));
            let pos = position.map_or_else(
                || format!("g.points.domain_position({dom}, k)"),
                |r| field(r, RustValKind::Vec3),
            );
            let rad = field(*radius, RustValKind::Float);
            format!(
                "Arc::new(reg_{}.mesh_to_points_with_fields({dom}, |g, k| ({sel}).then(|| ({pos}, {rad}))))",
                mesh.0
            )
        }
        GeoInstr::DistributePointsOnFaces {
            mesh,
            selection,
            weight,
            density_max,
            distance_min,
            seed,
            poisson_disk,
            legacy_normal,
            normal_attr,
            rotation_attr,
        } => {
            let corner_field = |reg: GeoReg, kind| {
                call_field_as(reg, kinds, kind, "&reg_m", "AttrDomainIr::Corner", "c")
            };
            let sel = selection.map_or_else(
                || "true".to_string(),
                |sr| corner_field(sr, RustValKind::Bool),
            );
            let mode = if *poisson_disk {
                format!(
                    "DistributeMode::Poisson {{ distance_min: {}, density_max: {} }}",
                    call_scalar_as(*distance_min, kinds, RustValKind::Float),
                    call_scalar_as(*density_max, kinds, RustValKind::Float),
                )
            } else {
                "DistributeMode::Random".to_string()
            };
            format!(
                "{{ let reg_m = Arc::clone(&reg_{0}); let weights: Vec<f32> = (0..reg_m.points.face_corners.len()).map(|c| if {sel} {{ {1} }} else {{ 0.0 }}).collect(); Arc::new(distribute_points_on_faces(&reg_m, &weights, &DistributeOptions {{ mode: {mode}, seed: {2}, legacy_normal: {legacy_normal}, normal_attr: Some({normal_attr:?}), rotation_attr: Some({rotation_attr:?}) }})) }}",
                mesh.0,
                corner_field(*weight, RustValKind::Float),
                call_scalar_as(*seed, kinds, RustValKind::Int),
            )
        }
        _ => emit_geo_instance_op_expr(kinds, instr),
    }
}

/// Rotate or Scale Instances call `method` on instances `regs[0]` with vector field `regs[1]`.
fn emit_instance_pivot_op(
    kinds: &[RustValKind],
    method: &str,
    [instances, vector]: [GeoReg; 2],
    selection: Option<GeoReg>,
    origin: Option<GeoReg>,
    local_space: bool,
) -> String {
    let sel = selection.map_or_else(
        || "true".to_string(),
        |sr| instance_field(sr, kinds, RustValKind::Bool),
    );
    let vector = instance_field(vector, kinds, RustValKind::Vec3);
    let origin = origin.map_or_else(
        || "Vec3::ZERO".to_string(),
        |r| instance_field(r, kinds, RustValKind::Vec3),
    );
    format!(
        "{{ let snap = Arc::clone(&reg_{}); let picks: Vec<Option<(Vec3, Vec3)>> = (0..{INSTANCES}).map(|k| ({sel}).then(|| ({vector}, {origin}))).collect(); Arc::new(Arc::unwrap_or_clone(snap).{method}(|k| picks[k].is_some(), |k| picks[k].unwrap_or_default().0, |k| picks[k].unwrap_or_default().1, {local_space})) }}",
        instances.0
    )
}

fn emit_geo_instance_op_expr(kinds: &[RustValKind], instr: &GeoInstr) -> String {
    match instr {
        GeoInstr::InstanceOnPoints {
            points,
            instance,
            selection,
            pick_instance,
            instance_index,
            rotation,
            scale,
        } => {
            let inst_opt = instance.map_or_else(
                || "None::<&GeoData>".to_string(),
                |ir| format!("Some(reg_{}.as_ref())", ir.0),
            );
            let sel = selection.map_or_else(
                || "true".to_string(),
                |sr| point_field(sr, kinds, RustValKind::Bool),
            );
            let idx = instance_index.map_or_else(
                || "0_i32".to_string(),
                |ir| point_field(ir, kinds, RustValKind::Int),
            );
            let rot = rotation.map_or_else(
                || "Vec3::ZERO".to_string(),
                |rr| point_field(rr, kinds, RustValKind::Vec3),
            );
            let sc = scale.map_or_else(
                || "Vec3::ONE".to_string(),
                |sr| point_field(sr, kinds, RustValKind::Vec3),
            );
            format!(
                "Arc::new(reg_{}.map_real_geometry(|real| real.map_point_and_curve_components_ref(|pts_g| pts_g.instance_on_points({inst_opt}, |_, k| {sel}, {pick_instance}, |_, k| {idx}, |_, k| {rot}, |_, k| {sc}))))",
                points.0
            )
        }
        GeoInstr::TranslateInstances {
            instances,
            selection,
            translation,
            local_space,
        } => {
            let sel = selection.map_or_else(
                || "true".to_string(),
                |sr| instance_field(sr, kinds, RustValKind::Bool),
            );
            let tr = instance_field(*translation, kinds, RustValKind::Vec3);
            format!(
                "{{ let snap = Arc::clone(&reg_{}); let picks: Vec<Option<Vec3>> = (0..{INSTANCES}).map(|k| ({sel}).then(|| {tr})).collect(); Arc::new(Arc::unwrap_or_clone(snap).translate_instances(|k| picks[k].is_some(), |k| picks[k].unwrap_or_default(), {local_space})) }}",
                instances.0
            )
        }
        GeoInstr::RotateInstances {
            instances,
            selection,
            rotation,
            pivot,
            local_space,
        } => emit_instance_pivot_op(
            kinds,
            "rotate_instances_about",
            [*instances, *rotation],
            *selection,
            *pivot,
            *local_space,
        ),
        GeoInstr::ScaleInstances {
            instances,
            selection,
            scale,
            center,
            local_space,
        } => emit_instance_pivot_op(
            kinds,
            "scale_instances_about",
            [*instances, *scale],
            *selection,
            *center,
            *local_space,
        ),
        GeoInstr::RealizeInstances {
            geo,
            selection,
            realize_all,
            depth,
        } => {
            let levels = realization_depth(kinds, *selection, *realize_all, *depth);
            format!(
                "{{ let snap = Arc::clone(&reg_{}); let levels: Vec<Option<i32>> = (0..{INSTANCES}).map(|k| {levels}).collect(); Arc::new(Arc::unwrap_or_clone(snap).realize_instances(&ctx.collections, &ctx.referenced_meshes, |k| levels[k])) }}",
                geo.0
            )
        }
        _ => "Arc::new(GeoData::default())".to_string(),
    }
}

fn emit_geo_curve_expr(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    match instr {
        GeoInstr::CurveStar {
            points,
            inner,
            outer,
            twist,
            selection,
        } => Some(format!(
            "Arc::new(GeoData::from_curves(Arc::new(EvaluatedCurve::star({}, {}, {}, {}, {selection:?}))))",
            call_scalar_as(*points, kinds, RustValKind::Int),
            call_scalar_as(*inner, kinds, RustValKind::Float),
            call_scalar_as(*outer, kinds, RustValKind::Float),
            call_scalar_as(*twist, kinds, RustValKind::Float),
        )),
        GeoInstr::CurveArc {
            resolution,
            definition,
            connect,
            invert,
        } => {
            let res = call_scalar_as(*resolution, kinds, RustValKind::Int);
            let connect = call_scalar_as(*connect, kinds, RustValKind::Bool);
            let invert = call_scalar_as(*invert, kinds, RustValKind::Bool);
            let float = |r| call_scalar_as(r, kinds, RustValKind::Float);
            let expr = match *definition {
                ArcDefinition::Radius(r, start, sweep) => format!(
                    "arc_radius({res}, {}, {}, {}, {connect}, {invert})",
                    float(r),
                    float(start),
                    float(sweep)
                ),
                ArcDefinition::Points(points, offset) => {
                    let [a, b, c] = points.map(|p| call_scalar_as(p, kinds, RustValKind::Vec3));
                    format!(
                        "arc_points({res}, [{a},{b},{c}], {}, {connect}, {invert})",
                        float(offset)
                    )
                }
            };
            Some(format!(
                "Arc::new(GeoData::from_curves(Arc::new(EvaluatedCurve::{expr})))"
            ))
        }
        _ => emit_curve_primitive_expr(kinds, instr),
    }
}

fn emit_curve_primitive_expr(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    match instr {
        GeoInstr::CurveLine { start, end } => Some(format!(
            "Arc::new(GeoData::from_curves(Arc::new(EvaluatedCurve::line({}, {}))))",
            call_scalar_as(*start, kinds, RustValKind::Vec3),
            call_scalar_as(*end, kinds, RustValKind::Vec3)
        )),
        GeoInstr::CurveLineDirection {
            start,
            direction,
            length,
        } => Some(format!(
            "Arc::new(GeoData::from_curves(Arc::new(bevy_blender_nodes::core::curves::ops::curve_line_direction({}, {}, {}))))",
            call_scalar_as(*start, kinds, RustValKind::Vec3),
            call_scalar_as(*direction, kinds, RustValKind::Vec3),
            call_scalar_as(*length, kinds, RustValKind::Float)
        )),
        GeoInstr::CurveCircle { resolution, radius } => Some(format!(
            "Arc::new(GeoData::from_curves(Arc::new(EvaluatedCurve::circle(({}).max(3) as u32, {}))))",
            call_scalar_as(*resolution, kinds, RustValKind::Int),
            call_scalar_as(*radius, kinds, RustValKind::Float)
        )),
        GeoInstr::CurveCirclePoints {
            resolution,
            p1,
            p2,
            p3,
        } => Some(format!(
            "Arc::new(GeoData::from_curves(Arc::new(bevy_blender_nodes::core::curves::ops::circle_from_points({}, {}, {}, {}).1)))",
            call_scalar_as(*resolution, kinds, RustValKind::Int),
            call_scalar_as(*p1, kinds, RustValKind::Vec3),
            call_scalar_as(*p2, kinds, RustValKind::Vec3),
            call_scalar_as(*p3, kinds, RustValKind::Vec3)
        )),
        GeoInstr::CurveQuadrilateral { width, height } => Some(format!(
            "Arc::new(GeoData::from_curves(Arc::new(EvaluatedCurve::quadrilateral({}, {}))))",
            call_scalar_as(*width, kinds, RustValKind::Float),
            call_scalar_as(*height, kinds, RustValKind::Float)
        )),
        GeoInstr::CurveQuadrilateralMode { mode, a, b, c, d } => {
            let mode_tok = match mode {
                QuadMode::Rectangle => "bevy_blender_nodes::core::QuadMode::Rectangle",
                QuadMode::Parallelogram => "bevy_blender_nodes::core::QuadMode::Parallelogram",
                QuadMode::Trapezoid => "bevy_blender_nodes::core::QuadMode::Trapezoid",
                QuadMode::Kite => "bevy_blender_nodes::core::QuadMode::Kite",
                QuadMode::Points => "bevy_blender_nodes::core::QuadMode::Points",
            };
            Some(format!(
                "Arc::new(GeoData::from_curves(Arc::new(bevy_blender_nodes::core::curves::ops::quadrilateral_mode({mode_tok}, {}, {}, {}, {}))))",
                call_scalar_as(*a, kinds, RustValKind::Vec3),
                call_scalar_as(*b, kinds, RustValKind::Vec3),
                call_scalar_as(*c, kinds, RustValKind::Vec3),
                call_scalar_as(*d, kinds, RustValKind::Vec3)
            ))
        }
        _ => emit_curve_spiral_or_bezier_expr(kinds, instr),
    }
}

/// Spiral and Bezier curve primitive expressions.
fn emit_curve_spiral_or_bezier_expr(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    match instr {
        GeoInstr::CurveSpiral {
            resolution,
            rotations,
            start_radius,
            end_radius,
            height,
            reverse,
        } => Some(format!(
            "Arc::new(GeoData::from_curves(Arc::new(EvaluatedCurve::spiral(({}).max(3) as u32, {}, {}, {}, {}, {reverse}))))",
            call_scalar_as(*resolution, kinds, RustValKind::Int),
            call_scalar_as(*rotations, kinds, RustValKind::Float),
            call_scalar_as(*start_radius, kinds, RustValKind::Float),
            call_scalar_as(*end_radius, kinds, RustValKind::Float),
            call_scalar_as(*height, kinds, RustValKind::Float)
        )),
        GeoInstr::CurveQuadraticBezier {
            resolution,
            start,
            middle,
            end,
        } => Some(format!(
            "Arc::new(GeoData::from_curves(Arc::new(EvaluatedCurve::quadratic_bezier(({}).max(2) as u32, {}, {}, {}))))",
            call_scalar_as(*resolution, kinds, RustValKind::Int),
            call_scalar_as(*start, kinds, RustValKind::Vec3),
            call_scalar_as(*middle, kinds, RustValKind::Vec3),
            call_scalar_as(*end, kinds, RustValKind::Vec3)
        )),
        GeoInstr::CurveBezierSegment {
            resolution,
            start,
            start_handle,
            end_handle,
            end,
            offset_handles,
        } => {
            let res = call_scalar_as(*resolution, kinds, RustValKind::Int);
            let p0 = call_scalar_as(*start, kinds, RustValKind::Vec3);
            let h0 = call_scalar_as(*start_handle, kinds, RustValKind::Vec3);
            let h1 = call_scalar_as(*end_handle, kinds, RustValKind::Vec3);
            let p1 = call_scalar_as(*end, kinds, RustValKind::Vec3);
            if *offset_handles {
                Some(format!(
                    "{{ let p0 = {p0}; let p1 = {p1}; Arc::new(GeoData::from_curves(Arc::new(EvaluatedCurve::bezier_segment(({res}).max(2) as u32, p0, p0 + {h0}, p1 + {h1}, p1)))) }}"
                ))
            } else {
                Some(format!(
                    "Arc::new(GeoData::from_curves(Arc::new(EvaluatedCurve::bezier_segment(({res}).max(2) as u32, {p0}, {h0}, {h1}, {p1}))))"
                ))
            }
        }
        _ => emit_geo_curve_edit_expr(kinds, instr),
    }
}

fn emit_geo_curve_edit_expr(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    let field = |r, kind| call_field_as(r, kinds, kind, "g", "AttrDomainIr::Curve", "k");
    let edit = |curves: GeoReg, selection: Option<GeoReg>, op: String| {
        let apply = selection.map_or_else(
            || format!("Some({op})"),
            |r| {
                format!(
                    "if {} {{ Some({op}) }} else {{ None }}",
                    field(r, RustValKind::Bool)
                )
            },
        );
        Some(format!(
            "Arc::new((*reg_{}).clone().map_splines(|g, k, sp| {apply}))",
            curves.0
        ))
    };
    match instr {
        GeoInstr::ResampleCurve {
            curves,
            selection,
            keep_last_segment,
            mode,
            count,
            length,
        } => {
            let op = match mode {
                CurveResampleMode::Count => format!(
                    "sp.resample_count(({}).max(1) as u32)",
                    field(*count, RustValKind::Int)
                ),
                CurveResampleMode::Length => format!(
                    "sp.resample_length({}, {keep_last_segment})",
                    field(*length, RustValKind::Float)
                ),
                CurveResampleMode::Evaluated => "sp.resample_evaluated()".to_string(),
            };
            edit(*curves, *selection, op)
        }
        GeoInstr::TrimCurve {
            curves,
            selection,
            start,
            end,
            use_length,
        } => edit(
            *curves,
            *selection,
            format!(
                "sp.trimmed({}, {}, {use_length})",
                field(*start, RustValKind::Float),
                field(*end, RustValKind::Float),
            ),
        ),
        GeoInstr::ReverseCurve { curves, selection } => {
            edit(*curves, *selection, "sp.reversed()".to_owned())
        }
        GeoInstr::SetSplineCyclic {
            curves,
            selection,
            cyclic,
        } => edit(
            *curves,
            *selection,
            format!("sp.with_cyclic({})", field(*cyclic, RustValKind::Bool)),
        ),
        GeoInstr::SetSplineResolution {
            curves,
            selection,
            resolution,
        } => edit(
            *curves,
            *selection,
            format!(
                "sp.with_spline_resolution({})",
                field(*resolution, RustValKind::Int)
            ),
        ),
        _ => emit_geo_curve_value_or_convert_expr(kinds, instr),
    }
}

/// Per-point curve values and curve-to-mesh/points conversions.
fn emit_geo_curve_value_or_convert_expr(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    match instr {
        GeoInstr::SetCurveRadius {
            curves,
            selection,
            radius: value,
        }
        | GeoInstr::SetCurveTilt {
            curves,
            selection,
            tilt: value,
        } => {
            let tilt = matches!(instr, GeoInstr::SetCurveTilt { .. });
            let point = |r, kind| call_field_as(r, kinds, kind, "g", "AttrDomainIr::Point", "k");
            let value = point(*value, RustValKind::Float);
            let apply = selection.map_or_else(
                || format!("Some({value})"),
                |r| {
                    format!(
                        "if {} {{ Some({value}) }} else {{ None }}",
                        point(r, RustValKind::Bool)
                    )
                },
            );
            Some(format!(
                "Arc::new((*reg_{}).clone().set_curve_values({tilt}, |g, k| {apply}))",
                curves.0
            ))
        }
        GeoInstr::CurveToMesh {
            curves,
            profile_curve,
            scale,
            fill_caps,
        } => {
            let prof = profile_curve.map_or_else(
                || "None".to_string(),
                |pr| format!("reg_{}.curves.as_deref()", pr.0),
            );
            let sc = call_scalar_as(*scale, kinds, RustValKind::Float);
            Some(format!(
                "Arc::new(reg_{}.curves.as_ref().map_or_else(GeoData::default, |c| curve_to_mesh(c, {prof}, {sc}, {fill_caps})))",
                curves.0
            ))
        }
        GeoInstr::CurveToPoints {
            curves,
            mode,
            count,
            length,
        } => {
            let args = match mode {
                CurveResampleMode::Count => format!(
                    "Some(&|g, k| {}), None",
                    call_field_as(
                        *count,
                        kinds,
                        RustValKind::Int,
                        "g",
                        "AttrDomainIr::Curve",
                        "k"
                    )
                ),
                CurveResampleMode::Length => format!(
                    "None, Some(&|g, k| {})",
                    call_field_as(
                        *length,
                        kinds,
                        RustValKind::Float,
                        "g",
                        "AttrDomainIr::Curve",
                        "k"
                    )
                ),
                CurveResampleMode::Evaluated => "None, None".to_string(),
            };
            Some(format!(
                "Arc::new(bevy_blender_nodes::core::curves::ops::curve_to_points_with_fields(&reg_{}, {args}))",
                curves.0
            ))
        }
        _ => emit_curve_ops_tier1(kinds, instr),
    }
}

fn emit_curve_ops_tier1(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    match instr {
        GeoInstr::SetSplineType {
            curves,
            selection,
            spline_type,
        } => {
            let st_tok = match spline_type {
                CurveType::Poly => "bevy_blender_nodes::core::CurveType::Poly",
                CurveType::CatmullRom => "bevy_blender_nodes::core::CurveType::CatmullRom",
                CurveType::Bezier => "bevy_blender_nodes::core::CurveType::Bezier",
                CurveType::Nurbs => "bevy_blender_nodes::core::CurveType::Nurbs",
            };
            let sel_expr = selection.map_or_else(
                || "true".to_string(),
                |s| call_field_as(s, kinds, RustValKind::Bool, "g", "AttrDomainIr::Curve", "k"),
            );
            Some(format!(
                "Arc::new(bevy_blender_nodes::core::curves::ops::set_spline_type_with_selection((*reg_{}).clone(), {st_tok}, &|g, k| {sel_expr}))",
                curves.0
            ))
        }
        GeoInstr::SubdivideCurve { curves, cuts } => {
            let c_expr = call_field_as(
                *cuts,
                kinds,
                RustValKind::Int,
                "g",
                "AttrDomainIr::Point",
                "k",
            );
            Some(format!(
                "Arc::new(bevy_blender_nodes::core::curves::ops::subdivide_curves_with_field((*reg_{}).clone(), &|g, k| {c_expr}))",
                curves.0
            ))
        }
        GeoInstr::FilletCurve {
            curves,
            mode,
            radius,
            limit_radius,
            count,
        } => {
            let mode_tok = match mode {
                FilletMode::Bezier => "bevy_blender_nodes::core::FilletMode::Bezier",
                FilletMode::Poly => "bevy_blender_nodes::core::FilletMode::Poly",
            };
            let r_expr = call_field_as(
                *radius,
                kinds,
                RustValKind::Float,
                "g",
                "AttrDomainIr::Point",
                "k",
            );
            let l_expr = call_scalar_as(*limit_radius, kinds, RustValKind::Bool);
            let c_expr = call_field_as(
                *count,
                kinds,
                RustValKind::Int,
                "g",
                "AttrDomainIr::Point",
                "k",
            );
            Some(format!(
                "Arc::new(bevy_blender_nodes::core::curves::ops::fillet_curves_with_fields((*reg_{}).clone(), {mode_tok}, {l_expr}, &|g, k| {r_expr}, Some(&|g, k| {c_expr})))",
                curves.0
            ))
        }
        _ => emit_curve_fill_or_build_expr(kinds, instr),
    }
}

/// Curve filling and building curves from points.
fn emit_curve_fill_or_build_expr(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    match instr {
        GeoInstr::FillCurve {
            curves,
            group_id,
            mode,
            fill_rule,
        } => {
            let mode_tok = match mode {
                FillMode::Triangles => "bevy_blender_nodes::core::FillMode::Triangles",
                FillMode::Ngons => "bevy_blender_nodes::core::FillMode::Ngons",
            };
            let rule_tok = match fill_rule {
                FillRule::EvenOdd => "bevy_blender_nodes::core::FillRule::EvenOdd",
                FillRule::NonZero => "bevy_blender_nodes::core::FillRule::NonZero",
            };
            let g_expr = call_field_as(
                *group_id,
                kinds,
                RustValKind::Int,
                "g",
                "AttrDomainIr::Curve",
                "k",
            );
            Some(format!(
                "Arc::new(bevy_blender_nodes::core::curves::ops::fill_curves_with_fields(&reg_{}, {mode_tok}, {rule_tok}, &|g, k| {g_expr}))",
                curves.0
            ))
        }
        GeoInstr::PointsToCurves {
            points,
            group_id,
            weight,
        } => {
            let g_expr = call_field_as(
                *group_id,
                kinds,
                RustValKind::Int,
                "g",
                "AttrDomainIr::Point",
                "k",
            );
            let w_expr = call_field_as(
                *weight,
                kinds,
                RustValKind::Float,
                "g",
                "AttrDomainIr::Point",
                "k",
            );
            Some(format!(
                "Arc::new(bevy_blender_nodes::core::curves::ops::points_to_curves_with_fields(&reg_{}, &|g, k| {g_expr}, &|g, k| {w_expr}))",
                points.0
            ))
        }
        _ => None,
    }
}

/// Stands for the [`ColumnMemo`](bevy_blender_nodes_core::ColumnMemo) of the field being emitted.
const COLUMN_MEMO: &str = "COLUMN_MEMO";

fn emit_field_instr_rust(
    out: &mut String,
    bundle: &CompiledAssetBundle,
    kinds: &[RustValKind],
    r: GeoReg,
    kind: RustValKind,
    instr: &GeoInstr,
    has_dynamic: bool,
) {
    let id = r.0;
    let ty = kind.rust_type_str();

    if let GeoInstr::ZonesVol(zv) = instr
        && crate::geo_lower::zones_vol::emit_rust_field_instr(
            out,
            bundle,
            kinds,
            r,
            kind,
            zv,
            has_dynamic,
        )
    {
        return;
    }

    // O(N) precomputed reductions (so per-point field reads stay O(1)):
    if let GeoInstr::AttributeStatistic {
        geo,
        domain,
        selection,
        attribute,
        stat,
    } = instr
    {
        let dom = domain_tokens(*domain);
        let g = geo.0;
        let sel = selection.map_or_else(
            || "true".to_string(),
            |sr| call_field_as(sr, kinds, RustValKind::Bool, &format!("&reg_{g}"), dom, "k"),
        );
        let attr = call_field_as(
            *attribute,
            kinds,
            RustValKind::Float,
            &format!("&reg_{g}"),
            dom,
            "k",
        );
        let field = match stat {
            StatisticKind::Mean => "mean",
            StatisticKind::Median => "median",
            StatisticKind::Sum => "sum",
            StatisticKind::Min => "min",
            StatisticKind::Max => "max",
            StatisticKind::Range => "range",
            StatisticKind::StdDev => "standard_deviation",
            StatisticKind::Variance => "variance",
        };
        let _ = writeln!(
            out,
            "        let pre_stat_{id}: f32 = {{ let n = reg_{g}.domain_len({dom}); let mut vals = Vec::with_capacity(n); for k in 0..n {{ if {sel} {{ vals.push({attr}); }} }} GeoData::compute_statistics(&vals).{field} }};"
        );
        let _ = writeln!(
            out,
            "        let reg_{id} = move |_g: &FieldCtx<'_>, _dom: AttrDomainIr, _i: usize| -> f32 {{ pre_stat_{id} }};"
        );
        return;
    }

    if let GeoInstr::BoundingBoxBound {
        geo,
        is_max,
        use_radius,
    } = instr
    {
        let radius = call_scalar_as(*use_radius, kinds, RustValKind::Bool);
        let side = if *is_max { "1" } else { "0" };
        let _ = writeln!(
            out,
            "        let pre_bb_{id}: Vec3 = reg_{}.bounds({radius}).unwrap_or_default().{side};",
            geo.0
        );
        let _ = writeln!(
            out,
            "        let reg_{id} = move |_g: &FieldCtx<'_>, _dom: AttrDomainIr, _i: usize| -> Vec3 {{ pre_bb_{id} }};"
        );
        return;
    }

    let body = if let Some(b) = emit_field_leaf_body(bundle, kinds, instr, has_dynamic) {
        b
    } else if let Some(b) = emit_field_math_body(kinds, instr) {
        b
    } else {
        emit_field_vec_rot_tex_body(kinds, kind, instr)
    };
    let columns = format!("columns_{id}");
    if body.contains(COLUMN_MEMO) {
        let _ = writeln!(out, "        let {columns} = ColumnMemo::default();");
    }
    let body = body.replace(COLUMN_MEMO, &columns);

    let _ = writeln!(
        out,
        "        let reg_{id} = |g: &FieldCtx<'_>, dom: AttrDomainIr, i: usize| -> {ty} {{ {body} }};"
    );
}

/// The generated field holding parameter `name`, or `None` when it is fixed at its default.
fn param_access(
    bundle: &CompiledAssetBundle,
    name: &str,
    rust_ident: &str,
    has_dynamic: bool,
) -> Option<String> {
    if bundle
        .report
        .inputs
        .iter()
        .any(|c| c.input.name == name && c.primary_stage == ExecStage::CpuCreation)
    {
        Some(format!("self.{rust_ident}"))
    } else if has_dynamic {
        Some(format!("dynamic.{rust_ident}"))
    } else {
        None
    }
}

fn emit_field_leaf_body(
    bundle: &CompiledAssetBundle,
    kinds: &[RustValKind],
    instr: &GeoInstr,
    has_dynamic: bool,
) -> Option<String> {
    match instr {
        GeoInstr::InputParam {
            name,
            rust_ident,
            default_value,
            is_int,
            is_bool,
        } => {
            let in_creation = bundle
                .report
                .inputs
                .iter()
                .find(|c| c.input.name == *name)
                .is_some_and(|c| c.primary_stage == ExecStage::CpuCreation);
            let expr = if in_creation {
                format!("self.{rust_ident}")
            } else if has_dynamic {
                format!("dynamic.{rust_ident}")
            } else if *is_bool {
                format!("{}", *default_value != 0.0)
            } else if *is_int {
                format!("{}_i32", default_value.round() as i32)
            } else {
                format!("{default_value:?}_f32")
            };
            Some(expr)
        }
        GeoInstr::VectorParam {
            name,
            rust_ident,
            default_value: [x, y, z],
        } => {
            if bundle
                .report
                .inputs
                .iter()
                .any(|c| c.input.name == *name && c.primary_stage == ExecStage::CpuCreation)
            {
                Some(format!("self.{rust_ident}"))
            } else if has_dynamic {
                Some(format!("dynamic.{rust_ident}"))
            } else {
                Some(format!("Vec3::new({x:?}_f32, {y:?}_f32, {z:?}_f32)"))
            }
        }
        GeoInstr::ColorParam {
            name,
            rust_ident,
            default_value: [r, g, b, a],
        } => {
            if bundle
                .report
                .inputs
                .iter()
                .any(|c| c.input.name == *name && c.primary_stage == ExecStage::CpuCreation)
            {
                Some(format!("self.{rust_ident}"))
            } else if has_dynamic {
                Some(format!("dynamic.{rust_ident}"))
            } else {
                Some(format!(
                    "Vec4::new({r:?}_f32, {g:?}_f32, {b:?}_f32, {a:?}_f32)"
                ))
            }
        }
        GeoInstr::MenuParam {
            name,
            rust_ident,
            default_tag,
        } => Some(
            param_access(bundle, name, rust_ident, has_dynamic)
                .unwrap_or_else(|| format!("{default_tag}_i32")),
        ),
        GeoInstr::MatrixParam {
            name,
            rust_ident,
            default_value,
        } => Some(
            param_access(bundle, name, rust_ident, has_dynamic)
                .unwrap_or_else(|| format!("Mat4::from_cols_array(&{default_value:?})")),
        ),
        GeoInstr::DrivenParam { variables, expr } => {
            Some(emit_driver_expr_rust(expr, variables, bundle, has_dynamic))
        }
        GeoInstr::ConstFloat(v) => Some(format!("{v:?}_f32")),
        GeoInstr::ConstInt(v) => Some(format!("{v}_i32")),
        GeoInstr::ConstBool(b) => Some(format!("{b}")),
        GeoInstr::ConstVec3([x, y, z]) => Some(format!("Vec3::new({x:?}, {y:?}, {z:?})")),
        GeoInstr::ConstMat4(cols) => Some(format!("Mat4::from_cols_array(&{cols:?})")),
        _ => emit_field_element_body(kinds, instr),
    }
}

/// Field bodies that read per-element data from the evaluated geometry.
fn emit_field_element_body(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    match instr {
        GeoInstr::InstanceRotation => Some("if dom == AttrDomainIr::Instance { g.instances.get(i).map_or(Quat::IDENTITY, |inst| inst.rotation_scale_zup(&ctx.collections).0) } else { Quat::IDENTITY }".into()),
        GeoInstr::InstanceScale => Some("if dom == AttrDomainIr::Instance { g.instances.get(i).map_or(Vec3::ZERO, |inst| inst.rotation_scale_zup(&ctx.collections).1) } else { Vec3::ZERO }".into()),
        GeoInstr::FieldPosition => Some(
            "if dom == AttrDomainIr::Instance { g.instances.get(i).map_or(Vec3::ZERO, |inst| inst.origin_zup(&ctx.collections)) } else { g.domain_position(dom, i) }"
                .to_string(),
        ),
        GeoInstr::FieldNormal => Some("g.domain_normal(dom, i)".to_string()),
        GeoInstr::FieldIndex => Some("(i as i32)".to_string()),
        GeoInstr::MeshInput { field,ty,threshold } => {
            let t=threshold.map_or_else(||"0.0".to_string(),|r|call_field_as(r,kinds,RustValKind::Float,"g","AttrDomainIr::Face","f"));
            let conv=match ty {
                AttrStorageType::Float=>"as_f32",
                AttrStorageType::Int=>"as_i32",
                AttrStorageType::Bool=>"as_bool",
                AttrStorageType::Vec3=>"as_vec3",
                AttrStorageType::Color=>"as_color",
                AttrStorageType::Quat=>"as_quat",
                AttrStorageType::Mat4=>"as_mat4",
            };
            Some(format!("bevy_blender_nodes::core::domain::MeshField::{field:?}.read(&g.points,dom,i,|f|{t}).{conv}()"))
        }
        GeoInstr::MeshTopo(op) => Some(crate::geo_lower::mesh_ops::emit_mesh_topo_body(kinds, op)),
        GeoInstr::SpatialQuery(op) => Some(
            crate::geo_lower::spatial_queries::emit_spatial_query_body(kinds, op),
        ),
        GeoInstr::GridQuery(op) => Some(crate::geo_lower::volume_ops::emit_query(kinds, op)),
        GeoInstr::CurveNode(op) => crate::geo_lower::curve_nodes::emit_field_body(kinds, op),
        GeoInstr::InstanceNode(op) => {
            crate::geo_lower::instance_nodes::emit_field_body(kinds, op)
        }
        GeoInstr::FieldId => Some("g.element_id(dom, i)".to_string()),
        GeoInstr::FieldRadius => Some("g.domain_radius(dom, i)".to_string()),
        GeoInstr::SplineLength => Some("g.spline_at(dom, i).map_or(0.0_f32, |s| s.total_length)".to_string()),
        GeoInstr::SplinePointCount => Some("g.spline_at(dom, i).map_or(0_i32, |s| s.control_point_count as i32)".to_string()),
        GeoInstr::CurveEndpointSelection { start, end } => Some(format!(
            "g.curve_endpoint_selection(dom, i, |curve| ({}, {}))",
            call_field_as(*start, kinds, RustValKind::Int, "g", "AttrDomainIr::Curve", "curve"),
            call_field_as(*end, kinds, RustValKind::Int, "g", "AttrDomainIr::Curve", "curve"),
        )),
        GeoInstr::CurveOfPoint { point, local } => Some(format!(
            "g.curve_of_point({}).{}",
            call_field_as(*point, kinds, RustValKind::Int, "g", "dom", "i"),
            usize::from(*local),
        )),
        GeoInstr::OffsetPointInCurve { point, offset, validity } => Some(format!(
            "g.offset_point_in_curve({}, {}).{}",
            call_field_as(*point, kinds, RustValKind::Int, "g", "dom", "i"),
            call_field_as(*offset, kinds, RustValKind::Int, "g", "dom", "i"),
            usize::from(*validity),
        )),
        GeoInstr::SplineParameter { kind } => Some(match kind {
            SplineParamKind::Length => "g.spline_parameter(dom, i).0",
            SplineParamKind::Factor => "g.spline_parameter(dom, i).1",
            SplineParamKind::Index => "g.spline_parameter(dom, i).2",
        }.to_string()),
        GeoInstr::FieldNamedAttribute { name, ty, .. } => {
            let conv = match ty {
                AttrStorageType::Float => "as_f32()",
                AttrStorageType::Int => "as_i32()",
                AttrStorageType::Bool => "as_bool()",
                AttrStorageType::Vec3 => "as_vec3()",
                AttrStorageType::Color => "as_color()",
                AttrStorageType::Quat => "as_quat()",
                AttrStorageType::Mat4 => "as_mat4()",
            };
            Some(format!(
                "g.attr_on_domain_full(dom, {name:?}, i).{conv}"
            ))
        }
        GeoInstr::FieldAttributeExists { name } => {
            Some(format!("g.has_attribute(dom, {name:?})"))
        }
        GeoInstr::BlurAttribute {
            value,
            iterations,
            weight,
            ty,
        } => Some(emit_blur_attribute_body(
            kinds,
            *value,
            *iterations,
            *weight,
            *ty,
        )),
        _ => emit_field_spatial_query_body(kinds, instr),
    }
}

fn emit_blur_attribute_body(
    kinds: &[RustValKind],
    value: GeoReg,
    iterations: GeoReg,
    weight: GeoReg,
    ty: AttrStorageType,
) -> String {
    let iters = call_field_as(iterations, kinds, RustValKind::Int, "g", "dom", "i");
    let wt = call_field_as(weight, kinds, RustValKind::Float, "g", "dom", "k");
    // `part` tells the color and alpha columns of one field apart.
    let column = |ty: &str, val: &str, part: u8| {
        format!(
            "{{ let iters = {iters}; {COLUMN_MEMO}.get(g, dom, [iters, {part}], || g.blur_column_{ty}(dom, iters, |k| {wt}, |k| {val})).get(i) }}"
        )
    };
    match ty {
        AttrStorageType::Float => {
            let val = call_field_as(value, kinds, RustValKind::Float, "g", "dom", "k");
            format!("{}.as_f32()", column("f32", &val, 0))
        }
        AttrStorageType::Int => {
            let val = call_field_as(value, kinds, RustValKind::Int, "g", "dom", "k");
            format!("{}.as_i32()", column("i32", &val, 0))
        }
        AttrStorageType::Bool => {
            let val = call_field_as(value, kinds, RustValKind::Bool, "g", "dom", "k");
            let as_float = format!("if {val} {{ 1.0_f32 }} else {{ 0.0_f32 }}");
            format!("({}.as_f32() >= 0.5_f32)", column("f32", &as_float, 0))
        }
        AttrStorageType::Vec3 => {
            let val = call_field_as(value, kinds, RustValKind::Vec3, "g", "dom", "k");
            format!("{}.as_vec3()", column("vec3", &val, 0))
        }
        AttrStorageType::Color => {
            let val = call_field_as(value, kinds, RustValKind::Color, "g", "dom", "k");
            format!(
                "{}.as_vec3().extend({}.as_f32())",
                column("vec3", &format!("({val}).truncate()"), 0),
                column("f32", &format!("({val}).w"), 1)
            )
        }
        // Blender's Blur Attribute has no rotation or matrix data type.
        AttrStorageType::Quat => call_field_as(value, kinds, RustValKind::Quat, "g", "dom", "i"),
        AttrStorageType::Mat4 => call_field_as(value, kinds, RustValKind::Mat4, "g", "dom", "i"),
    }
}

fn emit_field_spatial_query_body(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    match instr {
        GeoInstr::ArcMeasure {
            resolution,
            points,
            output,
        } => {
            let res = call_field_as(*resolution, kinds, RustValKind::Int, "g", "dom", "i");
            let [a, b, c] =
                points.map(|p| call_field_as(p, kinds, RustValKind::Vec3, "g", "dom", "i"));
            let index = match output {
                ArcMeasurement::Center => 0,
                ArcMeasurement::Normal => 1,
                ArcMeasurement::Radius => 2,
            };
            Some(format!(
                "EvaluatedCurve::arc_properties({res}, [{a},{b},{c}]).{index}"
            ))
        }
        GeoInstr::CurveCircleCenter { p1, p2, p3 } => Some(format!(
            "bevy_blender_nodes::core::curves::ops::circle_from_points(3, {}, {}, {}).0",
            call_field_as(*p1, kinds, RustValKind::Vec3, "g", "dom", "i"),
            call_field_as(*p2, kinds, RustValKind::Vec3, "g", "dom", "i"),
            call_field_as(*p3, kinds, RustValKind::Vec3, "g", "dom", "i")
        )),
        GeoInstr::SampleCurve {
            curves,
            param,
            use_length,
            use_all_curves,
            curve_index,
            output,
        } => {
            let p = call_field_as(*param, kinds, RustValKind::Float, "g", "dom", "i");
            let ci = call_field_as(*curve_index, kinds, RustValKind::Int, "g", "dom", "i");
            let (field, default) = match output {
                SampleCurveOutput::Position => ("position", "Vec3::ZERO"),
                SampleCurveOutput::Tangent => ("tangent", "Vec3::ZERO"),
                SampleCurveOutput::Normal => ("normal", "Vec3::ZERO"),
                SampleCurveOutput::Radius => ("radius", "0.0_f32"),
            };
            Some(format!(
                "reg_{}.curves.as_ref().map_or({default}, |c| bevy_blender_nodes::core::curves::ops::sample_curve_full(c, {ci}, {p}, {use_length}, {use_all_curves}).{field})",
                curves.0
            ))
        }
        _ => emit_field_curve_value_query_body(kinds, instr),
    }
}

/// Custom value sampling along curves and curve length queries.
fn emit_field_curve_value_query_body(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    match instr {
        GeoInstr::SampleCurveValue {
            curves,
            value_field,
            param,
            use_length,
            use_all_curves,
            curve_index,
            ty,
        } => {
            let p = call_field_as(*param, kinds, RustValKind::Float, "g", "dom", "i");
            let ci = call_field_as(*curve_index, kinds, RustValKind::Int, "g", "dom", "i");
            let (target, elem_ty, helper, default) = match ty {
                AttrStorageType::Float => (
                    RustValKind::Float,
                    "f32",
                    "sample_curve_value_f32",
                    "0.0_f32",
                ),
                AttrStorageType::Int => {
                    (RustValKind::Int, "i32", "sample_curve_value_i32", "0_i32")
                }
                AttrStorageType::Bool => (
                    RustValKind::Bool,
                    "bool",
                    "sample_curve_value_bool",
                    "false",
                ),
                AttrStorageType::Vec3 => (
                    RustValKind::Vec3,
                    "Vec3",
                    "sample_curve_value_vec3",
                    "Vec3::ZERO",
                ),
                // Rejected while lowering; colors are sampled as vectors.
                AttrStorageType::Color => return Some("Vec4::ZERO".to_string()),
                AttrStorageType::Quat => return Some("Quat::IDENTITY".to_string()),
                AttrStorageType::Mat4 => return Some("Mat4::IDENTITY".to_string()),
            };
            let v_expr = call_field_as(
                *value_field,
                kinds,
                target,
                &format!("&*reg_{}", curves.0),
                "AttrDomainIr::Point",
                "ctrl_start + j",
            );
            Some(format!(
                "reg_{0}.curves.as_ref().map_or({default}, |c| bevy_blender_nodes::core::curves::ops::sample_curve_location(c, {ci}, {p}, {use_length}, {use_all_curves}).map_or({default}, |(si, ctrl_start, i0, i1, frac)| {{ let sp = &c.splines[si]; let vals: Vec<{elem_ty}> = (0..sp.control_point_count).map(|j| {v_expr}).collect(); bevy_blender_nodes::core::curves::ops::{helper}(sp, &vals, i0, i1, frac) }}))",
                curves.0
            ))
        }
        GeoInstr::CurveLength { curves } => Some(format!(
            "reg_{}.curves.as_ref().map_or(0.0_f32, |c| c.total_length())",
            curves.0
        )),
        _ => emit_field_geometry_query_body(kinds, instr),
    }
}

/// Geometry sampling, domain size and field statistics queries.
fn emit_field_geometry_query_body(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    match instr {
        GeoInstr::SampleIndex {
            target_geo,
            domain,
            value_field,
            index_field,
            clamp,
        } => {
            let dom = domain_tokens(*domain);
            let si = call_field_as(*index_field, kinds, RustValKind::Int, "g", "dom", "i");
            let val_kind = kinds[value_field.0 as usize];
            let def_str = val_kind.default_expr_str();
            let val_call = format!("reg_{}(&reg_{}, {dom}, si)", value_field.0, target_geo.0);
            Some(format!(
                "reg_{}.sample_domain_index({dom}, {si}, {clamp}).map_or({def_str}, |si| {val_call})",
                target_geo.0
            ))
        }
        GeoInstr::SampleNearest {
            target_geo,
            domain,
            sample_position,
        } => {
            let dom = domain_tokens(*domain);
            let q = sample_position.map_or_else(
                || "g.domain_position(dom, i)".to_string(),
                |sp| call_field_as(sp, kinds, RustValKind::Vec3, "g", "dom", "i"),
            );
            Some(format!(
                "reg_{}.sample_nearest_on_domain({dom}, {q})",
                target_geo.0
            ))
        }
        GeoInstr::DomainSize { geo, component } => {
            let g = geo.0;
            let expr = match component {
                DomainSizeComponent::PointCount => {
                    format!("reg_{g}.mesh_points().map_or(0, PointTable::len) as i32")
                }
                DomainSizeComponent::CloudPointCount => {
                    format!("reg_{g}.cloud_points().map_or(0, PointTable::len) as i32")
                }
                DomainSizeComponent::CurvePointCount => {
                    format!("reg_{g}.curves.as_ref().map_or(0, |c| c.control_point_count()) as i32")
                }
                DomainSizeComponent::EdgeCount => format!("reg_{g}.points.edges.len() as i32"),
                DomainSizeComponent::FaceCount => format!("reg_{g}.points.face_count() as i32"),
                DomainSizeComponent::CornerCount => {
                    format!("reg_{g}.points.face_corners.len() as i32")
                }
                DomainSizeComponent::SplineCount => {
                    format!("reg_{g}.curves.as_ref().map_or(0, |c| c.splines.len()) as i32")
                }
                DomainSizeComponent::InstanceCount => format!("reg_{g}.instances.len() as i32"),
            };
            Some(expr)
        }
        GeoInstr::AccumulateField { .. }
        | GeoInstr::FieldAtIndex { .. }
        | GeoInstr::FieldOnDomain { .. }
        | GeoInstr::FieldStat { .. } => emit_field_stats_or_domain_body(kinds, instr),
        _ => None,
    }
}

const fn rust_kind_for_storage_ty(ty: AttrStorageType) -> RustValKind {
    match ty {
        AttrStorageType::Float => RustValKind::Float,
        AttrStorageType::Int => RustValKind::Int,
        AttrStorageType::Bool => RustValKind::Bool,
        AttrStorageType::Vec3 => RustValKind::Vec3,
        AttrStorageType::Color => RustValKind::Color,
        AttrStorageType::Quat => RustValKind::Quat,
        AttrStorageType::Mat4 => RustValKind::Mat4,
    }
}

fn rust_kind_for_field_ty(ty: FieldValueType) -> RustValKind {
    match ty {
        FieldValueType::Float => RustValKind::Float,
        FieldValueType::Int => RustValKind::Int,
        FieldValueType::Bool => RustValKind::Bool,
        FieldValueType::Vec3 => RustValKind::Vec3,
        // Only Field on Domain lowers colors as colors.
        FieldValueType::Color => RustValKind::Color,
        FieldValueType::Mat4 => RustValKind::Mat4,
    }
}

/// Reads this element from the column `values`, which is computed on `dom` once per geometry.
fn column_read(dom: &str, values: &str, read: &str) -> String {
    format!(
        "g.column_on_domain({dom}, dom, &{COLUMN_MEMO}.get(g, {dom}, [0, 0], || {values}), i).{read}()"
    )
}

fn emit_field_on_domain_body(
    kinds: &[RustValKind],
    value: GeoReg,
    domain: AttrDomainIr,
    ty: FieldValueType,
) -> String {
    let dom = domain_tokens(domain);
    let target_k = rust_kind_for_field_ty(ty);
    let val = call_field_as(value, kinds, target_k, "g", dom, "k");
    let own = call_field_as(value, kinds, target_k, "g", dom, "i");
    let (column, read) = match target_k {
        RustValKind::Int => ("Int", "as_i32"),
        RustValKind::Bool => ("Bool", "as_bool"),
        RustValKind::Vec3 => ("Vec3", "as_vec3"),
        RustValKind::Color => ("Color", "as_color"),
        RustValKind::Mat4 => ("Mat4", "as_mat4"),
        _ => ("Float", "as_f32"),
    };
    let item = if target_k == RustValKind::Color {
        format!("({val}).to_array()")
    } else {
        val
    };
    let values = format!(
        "AttrColumn::{column}((0..g.attribute_domain_len({dom})).map(|k| {item}).collect())"
    );
    format!(
        "if dom == {dom} {{ {own} }} else {{ {} }}",
        column_read(dom, &values, read)
    )
}

fn emit_field_stats_or_domain_body(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    match instr {
        GeoInstr::AccumulateField {
            value,
            group_id,
            domain,
            mode,
            ty,
        } => {
            let dom = domain_tokens(*domain);
            let mode_tok = match mode {
                AccumulateMode::Leading => "AccumulateMode::Leading",
                AccumulateMode::Trailing => "AccumulateMode::Trailing",
                AccumulateMode::Total => "AccumulateMode::Total",
            };
            let target_k = rust_kind_for_field_ty(*ty);
            let grp = call_field_as(*group_id, kinds, RustValKind::Int, "g", dom, "k");
            let val = call_field_as(*value, kinds, target_k, "g", dom, "k");
            let (method, read) = match target_k {
                RustValKind::Int => ("accumulate_column_i32", "as_i32"),
                RustValKind::Vec3 => ("accumulate_column_vec3", "as_vec3"),
                RustValKind::Mat4 => ("accumulate_column_mat4", "as_mat4"),
                _ => ("accumulate_column_f32", "as_f32"),
            };
            Some(column_read(
                dom,
                &format!("g.{method}({dom}, {mode_tok}, |k| {grp}, |k| {val})"),
                read,
            ))
        }
        GeoInstr::FieldAtIndex {
            value,
            index,
            domain,
            ty,
        } => {
            let dom = domain_tokens(*domain);
            let target_k = rust_kind_for_storage_ty(*ty);
            let idx = call_field_as(*index, kinds, RustValKind::Int, "g", "dom", "i");
            let val = call_field_as(*value, kinds, target_k, "g", dom, "ti");
            let def = target_k.default_expr_str();
            Some(format!(
                "g.field_at_index_target({dom}, {idx}).map_or({def}, |ti| {val})"
            ))
        }
        GeoInstr::FieldOnDomain { value, domain, ty } => {
            Some(emit_field_on_domain_body(kinds, *value, *domain, *ty))
        }
        GeoInstr::FieldStat {
            value,
            group_id,
            domain,
            op,
            ty,
        } => {
            let dom = domain_tokens(*domain);
            let op_tok = match op {
                FieldStatOp::Mean => "FieldStatOp::Mean",
                FieldStatOp::Median => "FieldStatOp::Median",
                FieldStatOp::Min => "FieldStatOp::Min",
                FieldStatOp::Max => "FieldStatOp::Max",
                FieldStatOp::StdDev => "FieldStatOp::StdDev",
                FieldStatOp::Variance => "FieldStatOp::Variance",
            };
            let target_k = rust_kind_for_field_ty(*ty);
            let grp = call_field_as(*group_id, kinds, RustValKind::Int, "g", dom, "k");
            let val = call_field_as(*value, kinds, target_k, "g", dom, "k");
            let (method, read) = match target_k {
                RustValKind::Int => ("field_stat_column_i32", "as_i32"),
                RustValKind::Vec3 => ("field_stat_column_vec3", "as_vec3"),
                _ => ("field_stat_column_f32", "as_f32"),
            };
            Some(column_read(
                dom,
                &format!("g.{method}({dom}, {op_tok}, |k| {grp}, |k| {val})"),
                read,
            ))
        }
        _ => None,
    }
}

fn emit_field_math_body(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    match instr {
        GeoInstr::Math { op, a, b, c, clamp } => Some(format!(
            "eval_blender_math(BlenderMathOp::{op:?}, {}, {}, {}, {clamp})",
            call_field_as(*a, kinds, RustValKind::Float, "g", "dom", "i"),
            call_field_as(*b, kinds, RustValKind::Float, "g", "dom", "i"),
            call_field_as(*c, kinds, RustValKind::Float, "g", "dom", "i"),
        )),
        GeoInstr::BooleanMath { op, a, b } => Some(format!(
            "eval_boolean_math(BooleanMathOp::{op:?}, {}, {})",
            call_field_as(*a, kinds, RustValKind::Bool, "g", "dom", "i"),
            call_field_as(*b, kinds, RustValKind::Bool, "g", "dom", "i"),
        )),
        GeoInstr::FloatToInt(input, rule) => {
            use crate::geo_lower::IntegerRounding;
            let method = match rule {
                IntegerRounding::Round => "round",
                IntegerRounding::Floor => "floor",
                IntegerRounding::Ceil => "ceil",
                IntegerRounding::Truncate => "trunc",
            };
            let value = call_field_as(*input, kinds, RustValKind::Float, "g", "dom", "i");
            Some(format!("({value}).{method}() as i32"))
        }
        GeoInstr::IntegerMath { op, a, b, .. } => Some(format!(
            "eval_integer_math(IntegerMathOp::{op:?}, {}, {})",
            call_field_as(*a, kinds, RustValKind::Int, "g", "dom", "i"),
            call_field_as(*b, kinds, RustValKind::Int, "g", "dom", "i"),
        )),
        GeoInstr::CompareInt { op, a, b } => Some(format!(
            "eval_compare_i32(CompareOp::{op:?}, {}, {})",
            call_field_as(*a, kinds, RustValKind::Int, "g", "dom", "i"),
            call_field_as(*b, kinds, RustValKind::Int, "g", "dom", "i"),
        )),
        GeoInstr::CompareVector {
            op,
            mode,
            a,
            b,
            threshold,
            epsilon,
        } => Some(format!(
            "eval_compare_vector(VectorCompareMode::{mode:?}, CompareOp::{op:?}, {}, {}, {}, {})",
            call_field_as(*a, kinds, RustValKind::Vec3, "g", "dom", "i"),
            call_field_as(*b, kinds, RustValKind::Vec3, "g", "dom", "i"),
            call_field_as(*threshold, kinds, RustValKind::Float, "g", "dom", "i"),
            call_field_as(*epsilon, kinds, RustValKind::Float, "g", "dom", "i"),
        )),
        GeoInstr::CompareScalar { op, a, b, epsilon } => Some(format!(
            "eval_compare_f32(CompareOp::{op:?}, {}, {}, {})",
            call_field_as(*a, kinds, RustValKind::Float, "g", "dom", "i"),
            call_field_as(*b, kinds, RustValKind::Float, "g", "dom", "i"),
            call_field_as(*epsilon, kinds, RustValKind::Float, "g", "dom", "i"),
        )),
        GeoInstr::MapRangeScalar {
            value,
            from_min,
            from_max,
            to_min,
            to_max,
            steps,
            interpolation,
            clamp,
        } => {
            let interp_tok = match interpolation {
                MapRangeInterp::Linear => "MapRangeInterp::Linear",
                MapRangeInterp::Stepped => "MapRangeInterp::Stepped",
                MapRangeInterp::Smoothstep => "MapRangeInterp::Smoothstep",
                MapRangeInterp::Smootherstep => "MapRangeInterp::Smootherstep",
            };
            Some(format!(
                "eval_map_range({}, {}, {}, {}, {}, {}, {interp_tok}, {clamp})",
                call_field_as(*value, kinds, RustValKind::Float, "g", "dom", "i"),
                call_field_as(*from_min, kinds, RustValKind::Float, "g", "dom", "i"),
                call_field_as(*from_max, kinds, RustValKind::Float, "g", "dom", "i"),
                call_field_as(*to_min, kinds, RustValKind::Float, "g", "dom", "i"),
                call_field_as(*to_max, kinds, RustValKind::Float, "g", "dom", "i"),
                call_field_as(*steps, kinds, RustValKind::Float, "g", "dom", "i"),
            ))
        }
        GeoInstr::ClampScalar {
            value, min, max, ..
        } => Some(format!(
            "{{ let v = {}; let lo = {}; let hi = {}; v.clamp(lo.min(hi), lo.max(hi)) }}",
            call_field_as(*value, kinds, RustValKind::Float, "g", "dom", "i"),
            call_field_as(*min, kinds, RustValKind::Float, "g", "dom", "i"),
            call_field_as(*max, kinds, RustValKind::Float, "g", "dom", "i"),
        )),
        _ => emit_field_mix_or_curve_body(kinds, instr),
    }
}

fn emit_field_mix_or_curve_body(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    match instr {
        GeoInstr::MixFloat {
            factor,
            a,
            b,
            clamp_factor,
        } => {
            let f = call_field_as(*factor, kinds, RustValKind::Float, "g", "dom", "i");
            let t = if *clamp_factor {
                format!("({f}).clamp(0.0, 1.0)")
            } else {
                f
            };
            Some(format!(
                "{{ let a = {}; let b = {}; a + (b - a) * ({t}) }}",
                call_field_as(*a, kinds, RustValKind::Float, "g", "dom", "i"),
                call_field_as(*b, kinds, RustValKind::Float, "g", "dom", "i"),
            ))
        }
        GeoInstr::MixVector {
            factor,
            a,
            b,
            clamp_factor,
        } => {
            let vec = |r| call_field_as(r, kinds, RustValKind::Vec3, "g", "dom", "i");
            Some(format!(
                "bevy_blender_nodes::openpbr::math::eval_vector_ternary(bevy_blender_nodes::openpbr::expr::VecTernaryOp::Mix{{clamp_factor:{clamp_factor}}}, {}, {}, {})",
                vec(*a),
                vec(*b),
                vec(*factor)
            ))
        }
        GeoInstr::MixRotation {
            factor,
            a,
            b,
            clamp_factor,
        } => {
            let f = call_field_as(*factor, kinds, RustValKind::Float, "g", "dom", "i");
            let t = if *clamp_factor {
                format!("({f}).clamp(0.0,1.0)")
            } else {
                f
            };
            Some(format!(
                "({}).slerp({}, {t})",
                call_field_as(*a, kinds, RustValKind::Quat, "g", "dom", "i"),
                call_field_as(*b, kinds, RustValKind::Quat, "g", "dom", "i"),
            ))
        }
        GeoInstr::MixVec3 {
            factor,
            a,
            b,
            clamp_factor,
            mode,
            clamp_result,
            color,
        } => {
            let f = call_field_as(*factor, kinds, RustValKind::Float, "g", "dom", "i");
            let t = if *clamp_factor {
                format!("({f}).clamp(0.0, 1.0)")
            } else {
                f
            };
            let blend = |a: &str, b: &str| {
                format!(
                    "bevy_blender_nodes::openpbr::math::blend_rgb(t, {a}, {b}, bevy_blender_nodes::openpbr::expr::ColorBlendMode::{mode:?}, {clamp_result})"
                )
            };
            let rgba = *color && [*a, *b].iter().any(|r| may_carry_alpha(kinds, *r));
            if !rgba {
                let va = call_field_as(*a, kinds, RustValKind::Vec3, "g", "dom", "i");
                let vb = call_field_as(*b, kinds, RustValKind::Vec3, "g", "dom", "i");
                return Some(format!("{{ let t = {t}; {} }}", blend(&va, &vb)));
            }
            let ca = call_field_as(*a, kinds, RustValKind::Color, "g", "dom", "i");
            let cb = call_field_as(*b, kinds, RustValKind::Color, "g", "dom", "i");
            let mix = *mode == openpbr_core::expr::ColorBlendMode::Mix;
            Some(format!(
                "{{ let t = {t}; let (ca, cb) = ({ca}, {cb}); {}.extend(bevy_blender_nodes::core::blend_alpha(t, ca.w, cb.w, {mix}, {clamp_result})) }}",
                blend("ca.truncate()", "cb.truncate()")
            ))
        }
        GeoInstr::Gamma { color, gamma } => {
            let exponent = call_field_as(*gamma, kinds, RustValKind::Float, "g", "dom", "i");
            if !may_carry_alpha(kinds, *color) {
                let rgb = call_field_as(*color, kinds, RustValKind::Vec3, "g", "dom", "i");
                return Some(format!(
                    "bevy_blender_nodes::openpbr::math::gamma_rgb({rgb}, {exponent})"
                ));
            }
            // Blender keeps the input alpha.
            let rgba = call_field_as(*color, kinds, RustValKind::Color, "g", "dom", "i");
            Some(format!(
                "{{ let c = {rgba}; bevy_blender_nodes::openpbr::math::gamma_rgb(c.truncate(), {exponent}).extend(c.w) }}"
            ))
        }
        _ => emit_field_ramp_or_curve_body(kinds, instr),
    }
}

/// Color ramp and float curve lookups.
fn emit_field_ramp_or_curve_body(kinds: &[RustValKind], instr: &GeoInstr) -> Option<String> {
    match instr {
        GeoInstr::ColorRamp { factor, ramp } => {
            let fac = call_field_as(*factor, kinds, RustValKind::Float, "g", "dom", "i");
            let (stops_lit, interp_tok) = emit_ramp_literals(ramp);
            Some(format!(
                "eval_color_ramp({fac}, &[{stops_lit}], {interp_tok})"
            ))
        }
        GeoInstr::FloatCurve {
            factor,
            value,
            curve,
        } => {
            let fac = call_field_as(*factor, kinds, RustValKind::Float, "g", "dom", "i");
            let val = call_field_as(*value, kinds, RustValKind::Float, "g", "dom", "i");
            if let Some(table) = curve.tables.first() {
                return Some(format!(
                    "bevy_blender_nodes::openpbr::curve::eval_table({fac}, {val}, {:?}, {:?}, {:?}, &{:?})",
                    table.range, table.slopes, table.clip, table.samples,
                ));
            }
            let pts: Vec<String> = curve
                .curves
                .first()
                .map(|c| {
                    c.iter()
                        .map(|[x, y]| format!("[{x:?}_f32, {y:?}_f32]"))
                        .collect()
                })
                .unwrap_or_default();
            Some(format!(
                "eval_float_curve({fac}, {val}, &[{}])",
                pts.join(", ")
            ))
        }
        _ => None,
    }
}

fn emit_ramp_literals(ramp: &ColorRampIr) -> (String, &'static str) {
    let interp = match ramp.interpolation.as_str() {
        "CONSTANT" => "RampInterp::Constant",
        "EASE" | "B_SPLINE" | "CARDINAL" => "RampInterp::Ease",
        _ => "RampInterp::Linear",
    };
    let stops: Vec<String> = ramp
        .stops
        .iter()
        .map(|s| {
            format!(
                "ColorRampStop {{ position: {:?}, color: [{:?}, {:?}, {:?}], alpha: {:?} }}",
                s.position, s.color[0], s.color[1], s.color[2], s.color[3]
            )
        })
        .collect();
    (stops.join(", "), interp)
}

fn emit_field_vec_rot_tex_body(
    kinds: &[RustValKind],
    out_kind: RustValKind,
    instr: &GeoInstr,
) -> String {
    match instr {
        GeoInstr::VecMathVector { op, a, b, c, scale } => format!(
            "eval_blender_vec_math(BlenderVecMathOp::{op:?}, {}, {}, {}, {}).0",
            call_field_as(*a, kinds, RustValKind::Vec3, "g", "dom", "i"),
            call_field_as(*b, kinds, RustValKind::Vec3, "g", "dom", "i"),
            call_field_as(*c, kinds, RustValKind::Vec3, "g", "dom", "i"),
            call_field_as(*scale, kinds, RustValKind::Float, "g", "dom", "i"),
        ),
        GeoInstr::VecMathValue { op, a, b, c, scale } => format!(
            "eval_blender_vec_math(BlenderVecMathOp::{op:?}, {}, {}, {}, {}).1",
            call_field_as(*a, kinds, RustValKind::Vec3, "g", "dom", "i"),
            call_field_as(*b, kinds, RustValKind::Vec3, "g", "dom", "i"),
            call_field_as(*c, kinds, RustValKind::Vec3, "g", "dom", "i"),
            call_field_as(*scale, kinds, RustValKind::Float, "g", "dom", "i"),
        ),
        GeoInstr::CombineXyz { x, y, z, alpha } => {
            let float = |r| call_field_as(r, kinds, RustValKind::Float, "g", "dom", "i");
            let rgb = format!("{}, {}, {}", float(*x), float(*y), float(*z));
            alpha.map_or_else(
                || format!("Vec3::new({rgb})"),
                |a| format!("Vec4::new({rgb}, {})", float(a)),
            )
        }
        GeoInstr::SeparateXyz { vec, component } => {
            let (ch, kind) = match component {
                0 => ("x", RustValKind::Vec3),
                1 => ("y", RustValKind::Vec3),
                2 => ("z", RustValKind::Vec3),
                _ => ("w", RustValKind::Color),
            };
            format!(
                "({}).{ch}",
                call_field_as(*vec, kinds, kind, "g", "dom", "i")
            )
        }
        GeoInstr::VectorRotate {
            mode,
            invert,
            vector,
            center,
            axis,
            angle,
            rotation,
        } => {
            let mode_tok = match mode {
                VectorRotateMode::AxisAngle => "VectorRotateMode::AxisAngle",
                VectorRotateMode::XAxis => "VectorRotateMode::XAxis",
                VectorRotateMode::YAxis => "VectorRotateMode::YAxis",
                VectorRotateMode::ZAxis => "VectorRotateMode::ZAxis",
                VectorRotateMode::EulerXyz => "VectorRotateMode::EulerXyz",
            };
            format!(
                "vector_rotate({mode_tok}, {}, {}, {}, {}, {}, {invert})",
                call_field_as(*vector, kinds, RustValKind::Vec3, "g", "dom", "i"),
                call_field_as(*center, kinds, RustValKind::Vec3, "g", "dom", "i"),
                call_field_as(*axis, kinds, RustValKind::Vec3, "g", "dom", "i"),
                call_field_as(*angle, kinds, RustValKind::Float, "g", "dom", "i"),
                call_field_as(*rotation, kinds, RustValKind::Vec3, "g", "dom", "i"),
            )
        }
        other => emit_field_quat_body(kinds, out_kind, other),
    }
}

fn emit_field_quat_body(kinds: &[RustValKind], out_kind: RustValKind, instr: &GeoInstr) -> String {
    match instr {
        GeoInstr::AxesToRotation {
            primary_axis,
            secondary_axis,
            primary,
            secondary,
        } => format!(
            "axes_to_rotation(AlignAxis::{primary_axis:?}, AlignAxis::{secondary_axis:?}, {}, {})",
            call_field_as(*primary, kinds, RustValKind::Vec3, "g", "dom", "i"),
            call_field_as(*secondary, kinds, RustValKind::Vec3, "g", "dom", "i"),
        ),
        GeoInstr::AlignRotationToVector {
            axis,
            pivot,
            rotation,
            factor,
            vector,
        } => {
            let ax = match axis {
                AlignAxis::X => "AlignAxis::X",
                AlignAxis::Y => "AlignAxis::Y",
                AlignAxis::Z => "AlignAxis::Z",
            };
            let pv = match pivot {
                AlignPivot::Auto => "AlignPivot::Auto",
                AlignPivot::X => "AlignPivot::X",
                AlignPivot::Y => "AlignPivot::Y",
                AlignPivot::Z => "AlignPivot::Z",
            };
            let base = rotation.map_or_else(
                || "Quat::IDENTITY".to_string(),
                |rr| call_field_as(rr, kinds, RustValKind::Quat, "g", "dom", "i"),
            );
            format!(
                "align_rotation_to_vector({ax}, {pv}, {base}, {}, {})",
                call_field_as(*factor, kinds, RustValKind::Float, "g", "dom", "i"),
                call_field_as(*vector, kinds, RustValKind::Vec3, "g", "dom", "i"),
            )
        }
        GeoInstr::RotateVector { vector, rotation } => format!(
            "({}) * ({})",
            call_field_as(*rotation, kinds, RustValKind::Quat, "g", "dom", "i"),
            call_field_as(*vector, kinds, RustValKind::Vec3, "g", "dom", "i"),
        ),
        GeoInstr::RotateRotation {
            rotation_a,
            rotation_b,
            local_space,
        } => format!(
            "rotate_rotation({}, {}, {local_space})",
            call_field_as(*rotation_a, kinds, RustValKind::Quat, "g", "dom", "i"),
            call_field_as(*rotation_b, kinds, RustValKind::Quat, "g", "dom", "i"),
        ),
        GeoInstr::RotationToEuler { rotation } => format!(
            "quat_to_euler_xyz({})",
            call_field_as(*rotation, kinds, RustValKind::Quat, "g", "dom", "i")
        ),
        GeoInstr::EulerToRotation { euler } => format!(
            "euler_xyz_to_quat({})",
            call_field_as(*euler, kinds, RustValKind::Vec3, "g", "dom", "i")
        ),
        GeoInstr::AxisAngleToRotation { axis, angle } => format!(
            "{{ let ax = ({}).normalize_or_zero(); if ax.length_squared() > 0.0 {{ Quat::from_axis_angle(ax, {}) }} else {{ Quat::IDENTITY }} }}",
            call_field_as(*axis, kinds, RustValKind::Vec3, "g", "dom", "i"),
            call_field_as(*angle, kinds, RustValKind::Float, "g", "dom", "i"),
        ),
        GeoInstr::InvertRotation { rotation } => format!(
            "({}).conjugate()",
            call_field_as(*rotation, kinds, RustValKind::Quat, "g", "dom", "i")
        ),
        other => emit_field_tex_or_switch_body(kinds, out_kind, other),
    }
}

fn emit_field_tex_or_switch_body(
    kinds: &[RustValKind],
    out_kind: RustValKind,
    instr: &GeoInstr,
) -> String {
    match instr {
        GeoInstr::RandomValue {
            data_type,
            min,
            max,
            probability,
            id,
            seed,
        } => {
            let id_e = id.map_or_else(
                || "g.element_id(dom, i)".to_string(),
                |ir| call_field_as(ir, kinds, RustValKind::Int, "g", "dom", "i"),
            );
            let sd_e = call_field_as(*seed, kinds, RustValKind::Int, "g", "dom", "i");
            match data_type {
                RandomDataType::Float => format!(
                    "random_value_float({}, {}, {id_e}, {sd_e})",
                    call_field_as(*min, kinds, RustValKind::Float, "g", "dom", "i"),
                    call_field_as(*max, kinds, RustValKind::Float, "g", "dom", "i"),
                ),
                RandomDataType::Int => format!(
                    "random_value_int({}, {}, {id_e}, {sd_e})",
                    call_field_as(*min, kinds, RustValKind::Int, "g", "dom", "i"),
                    call_field_as(*max, kinds, RustValKind::Int, "g", "dom", "i"),
                ),
                RandomDataType::Bool => format!(
                    "random_value_bool({}, {id_e}, {sd_e})",
                    call_field_as(*probability, kinds, RustValKind::Float, "g", "dom", "i"),
                ),
                RandomDataType::Vec3 => format!(
                    "random_value_vec3({}, {}, {id_e}, {sd_e})",
                    call_field_as(*min, kinds, RustValKind::Vec3, "g", "dom", "i"),
                    call_field_as(*max, kinds, RustValKind::Vec3, "g", "dom", "i"),
                ),
            }
        }
        other => emit_field_wave_or_switch_body(kinds, out_kind, other),
    }
}

fn emit_texture_kernel(
    kinds: &[RustValKind],
    kernel: openpbr_core::textures::TextureKernel,
    output: openpbr_core::textures::TextureOutput,
    vector: Option<GeoReg>,
    inputs: &[GeoReg],
) -> String {
    let pos = vector.map_or_else(
        || "g.points.domain_position(dom, i)".to_string(),
        |vr| call_field_as(vr, kinds, RustValKind::Vec3, "g", "dom", "i"),
    );
    let values: Vec<String> = kernel
        .sockets()
        .iter()
        .zip(inputs)
        .map(|(&(_, socket), &reg)| match socket {
            openpbr_core::textures::TextureSocket::Float(_) => format!(
                "Vec3::splat({})",
                call_field_as(reg, kinds, RustValKind::Float, "g", "dom", "i")
            ),
            openpbr_core::textures::TextureSocket::Vector(_) => {
                call_field_as(reg, kinds, RustValKind::Vec3, "g", "dom", "i")
            }
        })
        .collect();
    let component = if output.is_vector() { "" } else { ".x" };
    format!(
        "{}.evaluate({pos}, &[{}], textures::TextureOutput::{output:?}){component}",
        kernel.rust_literal(),
        values.join(", ")
    )
}

fn emit_field_wave_or_switch_body(
    kinds: &[RustValKind],
    out_kind: RustValKind,
    instr: &GeoInstr,
) -> String {
    match instr {
        GeoInstr::ProceduralTexture {
            kernel,
            output,
            vector,
            inputs,
        } => emit_texture_kernel(kinds, *kernel, *output, *vector, inputs),
        GeoInstr::CheckerTexture3d { vector, scale } => {
            let pos = vector.map_or_else(
                || "g.points.domain_position(dom, i)".to_string(),
                |vr| call_field_as(vr, kinds, RustValKind::Vec3, "g", "dom", "i"),
            );
            let sc = call_field_as(*scale, kinds, RustValKind::Float, "g", "dom", "i");
            format!(
                "{{ let c = (({pos}) * ({sc})).floor(); if ((c.x as i32) + (c.y as i32) + (c.z as i32)).rem_euclid(2) == 0 {{ 1.0_f32 }} else {{ 0.0_f32 }} }}"
            )
        }
        GeoInstr::GradientTexture3d { vector, kind } => {
            let pos = vector.map_or_else(
                || "g.points.domain_position(dom, i)".to_string(),
                |vr| call_field_as(vr, kinds, RustValKind::Vec3, "g", "dom", "i"),
            );
            let body = match kind {
                GradientKind::Linear => "p.x.clamp(0.0, 1.0)",
                GradientKind::Quadratic => "p.x.clamp(0.0, 1.0).powi(2)",
                GradientKind::Easing => "{ let t = p.x.clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) }",
                GradientKind::Diagonal => "f32::midpoint(p.x, p.y).clamp(0.0, 1.0)",
                GradientKind::Spherical => "(1.0 - p.length()).max(0.0)",
                GradientKind::QuadraticSphere => "(1.0 - p.length()).max(0.0).powi(2)",
                GradientKind::Radial => "p.y.atan2(p.x) / std::f32::consts::TAU + 0.5",
            };
            format!("{{ let p = {pos}; {body} }}")
        }
        GeoInstr::ZonesVol(zv) => crate::geo_lower::zones_vol::rust_field_expr(kinds, out_kind, zv),
        GeoInstr::SwitchValue {
            cond,
            if_false,
            if_true,
            ..
        } => format!(
            "if {} {{ {} }} else {{ {} }}",
            call_field_as(*cond, kinds, RustValKind::Bool, "g", "dom", "i"),
            call_field_as(*if_true, kinds, out_kind, "g", "dom", "i"),
            call_field_as(*if_false, kinds, out_kind, "g", "dom", "i"),
        ),
        GeoInstr::IndexSwitchValue {
            index, branches, ..
        } => {
            if branches.is_empty() {
                out_kind.default_expr_str().to_string()
            } else {
                let idx = call_field_as(*index, kinds, RustValKind::Int, "g", "dom", "i");
                let opts: Vec<String> = branches
                    .iter()
                    .map(|b| call_field_as(*b, kinds, out_kind, "g", "dom", "i"))
                    .collect();
                // Blender fills an out-of-range index with the type's default value.
                format!(
                    "{{ let opts = [{}]; usize::try_from({idx}).ok().and_then(|k| opts.get(k).copied()).unwrap_or({}) }}",
                    opts.join(", "),
                    out_kind.default_expr_str()
                )
            }
        }
        _ => emit_field_matrix_body(kinds, instr, out_kind),
    }
}

fn emit_field_matrix_body(
    kinds: &[RustValKind],
    instr: &GeoInstr,
    out_kind: RustValKind,
) -> String {
    match instr {
        GeoInstr::CombineMatrix(elems) => {
            let args: Vec<String> = elems
                .iter()
                .map(|r| call_field_as(*r, kinds, RustValKind::Float, "g", "dom", "i"))
                .collect();
            format!("combine_matrix([{}])", args.join(", "))
        }
        GeoInstr::SeparateMatrix { matrix, col, row } => format!(
            "separate_matrix_element({}, {col}, {row})",
            call_field_as(*matrix, kinds, RustValKind::Mat4, "g", "dom", "i"),
        ),
        GeoInstr::CombineTransform {
            translation,
            rotation,
            scale,
        } => format!(
            "combine_transform({}, {}, {})",
            call_field_as(*translation, kinds, RustValKind::Vec3, "g", "dom", "i"),
            call_field_as(*rotation, kinds, RustValKind::Quat, "g", "dom", "i"),
            call_field_as(*scale, kinds, RustValKind::Vec3, "g", "dom", "i"),
        ),
        GeoInstr::SeparateTransform { transform, output } => {
            let m = call_field_as(*transform, kinds, RustValKind::Mat4, "g", "dom", "i");
            let idx = match output {
                SeparateTransformOut::Translation => "0",
                SeparateTransformOut::Rotation => "1",
                SeparateTransformOut::Scale => "2",
            };
            format!("separate_transform({m}).{idx}")
        }
        GeoInstr::MatrixMultiply { a, b } => format!(
            "matrix_multiply({}, {})",
            call_field_as(*a, kinds, RustValKind::Mat4, "g", "dom", "i"),
            call_field_as(*b, kinds, RustValKind::Mat4, "g", "dom", "i"),
        ),
        GeoInstr::InvertMatrix {
            matrix,
            want_invertible,
        } => {
            let m = call_field_as(*matrix, kinds, RustValKind::Mat4, "g", "dom", "i");
            if *want_invertible {
                format!("invert_matrix({m}).1")
            } else {
                format!("invert_matrix({m}).0")
            }
        }
        GeoInstr::TransposeMatrix(matrix) => format!(
            "transpose_matrix({})",
            call_field_as(*matrix, kinds, RustValKind::Mat4, "g", "dom", "i"),
        ),
        GeoInstr::MatrixDeterminant(matrix) => format!(
            "matrix_determinant({})",
            call_field_as(*matrix, kinds, RustValKind::Mat4, "g", "dom", "i"),
        ),
        GeoInstr::MatrixSvd { matrix, output } => {
            let m = call_field_as(*matrix, kinds, RustValKind::Mat4, "g", "dom", "i");
            let idx = match output {
                MatrixSvdOut::U => "0",
                MatrixSvdOut::S => "1",
                MatrixSvdOut::V => "2",
            };
            format!("matrix_svd({m}).{idx}")
        }
        GeoInstr::TransformPoint { vector, transform } => format!(
            "transform_point({}, {})",
            call_field_as(*vector, kinds, RustValKind::Vec3, "g", "dom", "i"),
            call_field_as(*transform, kinds, RustValKind::Mat4, "g", "dom", "i"),
        ),
        GeoInstr::TransformDirection {
            direction,
            transform,
        } => format!(
            "transform_direction({}, {})",
            call_field_as(*direction, kinds, RustValKind::Vec3, "g", "dom", "i"),
            call_field_as(*transform, kinds, RustValKind::Mat4, "g", "dom", "i"),
        ),
        GeoInstr::ProjectPoint { vector, transform } => format!(
            "project_point({}, {})",
            call_field_as(*vector, kinds, RustValKind::Vec3, "g", "dom", "i"),
            call_field_as(*transform, kinds, RustValKind::Mat4, "g", "dom", "i"),
        ),
        _ => emit_field_rotation_body(kinds, instr, out_kind),
    }
}

/// Euler and quaternion rotation field bodies.
fn emit_field_rotation_body(
    kinds: &[RustValKind],
    instr: &GeoInstr,
    out_kind: RustValKind,
) -> String {
    match instr {
        GeoInstr::AlignEulerToVector {
            rotation,
            factor,
            vector,
            axis,
            pivot,
        } => format!(
            "align_euler_to_vector({}, {}, {}, {axis}, {pivot})",
            call_field_as(*rotation, kinds, RustValKind::Vec3, "g", "dom", "i"),
            call_field_as(*factor, kinds, RustValKind::Float, "g", "dom", "i"),
            call_field_as(*vector, kinds, RustValKind::Vec3, "g", "dom", "i"),
        ),
        GeoInstr::RotateEuler {
            rotation,
            rotate_by,
            axis,
            angle,
            is_axis_angle,
            is_local,
        } => format!(
            "rotate_euler({}, {}, {}, {}, {is_axis_angle}, {is_local})",
            call_field_as(*rotation, kinds, RustValKind::Vec3, "g", "dom", "i"),
            call_field_as(*rotate_by, kinds, RustValKind::Vec3, "g", "dom", "i"),
            call_field_as(*axis, kinds, RustValKind::Vec3, "g", "dom", "i"),
            call_field_as(*angle, kinds, RustValKind::Float, "g", "dom", "i"),
        ),
        GeoInstr::QuaternionToRotation { w, x, y, z } => format!(
            "quaternion_to_rotation({}, {}, {}, {})",
            call_field_as(*w, kinds, RustValKind::Float, "g", "dom", "i"),
            call_field_as(*x, kinds, RustValKind::Float, "g", "dom", "i"),
            call_field_as(*y, kinds, RustValKind::Float, "g", "dom", "i"),
            call_field_as(*z, kinds, RustValKind::Float, "g", "dom", "i"),
        ),
        GeoInstr::RotationToQuaternion { rotation, comp } => format!(
            "rotation_to_quaternion_elem({}, {comp})",
            call_field_as(*rotation, kinds, RustValKind::Quat, "g", "dom", "i"),
        ),
        GeoInstr::RotationToAxisAngle {
            rotation,
            want_angle,
        } => {
            let idx = if *want_angle { "1" } else { "0" };
            format!(
                "rotation_to_axis_angle({}).{idx}",
                call_field_as(*rotation, kinds, RustValKind::Quat, "g", "dom", "i"),
            )
        }
        _ => emit_field_hash_or_util_body(kinds, instr, out_kind),
    }
}

/// Hashing, blackbody and radial tiling field bodies.
fn emit_field_hash_or_util_body(
    kinds: &[RustValKind],
    instr: &GeoInstr,
    out_kind: RustValKind,
) -> String {
    match instr {
        GeoInstr::HashValue {
            data_type,
            value,
            alpha,
            string_val,
            seed,
        } => {
            let s = call_field_as(*seed, kinds, RustValKind::Int, "g", "dom", "i");
            match data_type {
                HashDataType::Int => format!(
                    "hash_value_int({}, {s})",
                    call_field_as(*value, kinds, RustValKind::Int, "g", "dom", "i")
                ),
                HashDataType::Float => format!(
                    "hash_value_float({}, {s})",
                    call_field_as(*value, kinds, RustValKind::Float, "g", "dom", "i")
                ),
                HashDataType::Vector => format!(
                    "hash_value_vec3({}, {s})",
                    call_field_as(*value, kinds, RustValKind::Vec3, "g", "dom", "i")
                ),
                HashDataType::Color => {
                    let c = call_field_as(*value, kinds, RustValKind::Vec3, "g", "dom", "i");
                    let a = alpha.map_or_else(
                        || "1.0_f32".to_owned(),
                        |r| call_field_as(r, kinds, RustValKind::Float, "g", "dom", "i"),
                    );
                    format!("{{ let c = {c}; hash_value_color([c.x, c.y, c.z, {a}], {s}) }}")
                }
                HashDataType::Rotation => format!(
                    "hash_value_quat({}, {s})",
                    call_field_as(*value, kinds, RustValKind::Quat, "g", "dom", "i")
                ),
                HashDataType::Matrix => format!(
                    "hash_value_mat4({}, {s})",
                    call_field_as(*value, kinds, RustValKind::Mat4, "g", "dom", "i")
                ),
                HashDataType::String => format!(
                    "hash_value_string({:?}, {s})",
                    string_val.as_deref().unwrap_or("")
                ),
            }
        }
        GeoInstr::Blackbody { temperature } => format!(
            "{{ let c = blackbody_temperature_to_rgb({}); Vec3::new(c[0], c[1], c[2]) }}",
            call_field_as(*temperature, kinds, RustValKind::Float, "g", "dom", "i"),
        ),
        GeoInstr::RadialTiling {
            vector,
            sides,
            roundness,
            normalize,
            output,
        } => {
            let idx = match output {
                RadialTilingOut::SegmentCoordinates => "0",
                RadialTilingOut::SegmentId => "1",
                RadialTilingOut::SegmentWidth => "2",
                RadialTilingOut::SegmentRotation => "3",
            };
            format!(
                "radial_tiling({}, {}, {}, {normalize}).{idx}",
                call_field_as(*vector, kinds, RustValKind::Vec3, "g", "dom", "i"),
                call_field_as(*sides, kinds, RustValKind::Float, "g", "dom", "i"),
                call_field_as(*roundness, kinds, RustValKind::Float, "g", "dom", "i"),
            )
        }
        _ => out_kind.default_expr_str().to_string(),
    }
}

/// Compiles a [`DriverExprIr`] directly into a native Rust `f32` expression.
pub fn emit_driver_expr_rust(
    expr: &DriverExprIr,
    variables: &BTreeMap<String, String>,
    bundle: &CompiledAssetBundle,
    has_dynamic: bool,
) -> String {
    match expr {
        DriverExprIr::Literal(v) => format!("{v:?}_f32"),
        DriverExprIr::Var(vname) => {
            let pname = variables.get(vname).map_or(vname.as_str(), String::as_str);
            if let Some(cls) = bundle.report.inputs.iter().find(|c| c.input.name == pname) {
                let ident = &cls.input.rust_ident;
                let accessor = if cls.primary_stage == ExecStage::CpuCreation {
                    format!("self.{ident}")
                } else if has_dynamic {
                    format!("dynamic.{ident}")
                } else {
                    return format!("{:?}_f32", cls.input.default_value.as_f32());
                };
                match cls.input.value_type {
                    bevy_blender_nodes_ir::ValueType::Bool => {
                        format!("(if {accessor} {{ 1.0_f32 }} else {{ 0.0_f32 }})")
                    }
                    bevy_blender_nodes_ir::ValueType::Int => format!("({accessor} as f32)"),
                    bevy_blender_nodes_ir::ValueType::Vec3
                    | bevy_blender_nodes_ir::ValueType::Color
                    | bevy_blender_nodes_ir::ValueType::Rotation => format!("{accessor}.x"),
                    _ => accessor,
                }
            } else {
                "0.0_f32".to_string()
            }
        }
        DriverExprIr::UnaryNeg(inner) => {
            format!(
                "(-({}))",
                emit_driver_expr_rust(inner, variables, bundle, has_dynamic)
            )
        }
        DriverExprIr::Binary { op, lhs, rhs } => {
            let a = emit_driver_expr_rust(lhs, variables, bundle, has_dynamic);
            let b = emit_driver_expr_rust(rhs, variables, bundle, has_dynamic);
            match op {
                DriverBinOp::Add => format!("({a} + {b})"),
                DriverBinOp::Sub => format!("({a} - {b})"),
                DriverBinOp::Mul => format!("({a} * {b})"),
                DriverBinOp::Div => {
                    format!("(if ({b}).abs() < 1e-12 {{ 0.0_f32 }} else {{ {a} / {b} }})")
                }
                DriverBinOp::Rem => {
                    format!("(if ({b}).abs() < 1e-12 {{ 0.0_f32 }} else {{ {a} % {b} }})")
                }
                DriverBinOp::Pow => format!("({a}).max(0.0_f32).powf({b})"),
            }
        }
        DriverExprIr::Call { func, args } => {
            let ea: Vec<String> = args
                .iter()
                .map(|x| emit_driver_expr_rust(x, variables, bundle, has_dynamic))
                .collect();
            emit_driver_call_rust(*func, ea)
        }
        DriverExprIr::Select {
            cond_op,
            lhs,
            rhs,
            if_true,
            if_false,
        } => {
            let a = emit_driver_expr_rust(lhs, variables, bundle, has_dynamic);
            let b = emit_driver_expr_rust(rhs, variables, bundle, has_dynamic);
            let t = emit_driver_expr_rust(if_true, variables, bundle, has_dynamic);
            let f = emit_driver_expr_rust(if_false, variables, bundle, has_dynamic);
            let cmp = match cond_op {
                DriverCmpOp::Lt => format!("({a} < {b})"),
                DriverCmpOp::Le => format!("({a} <= {b})"),
                DriverCmpOp::Gt => format!("({a} > {b})"),
                DriverCmpOp::Ge => format!("({a} >= {b})"),
                DriverCmpOp::Eq => format!("(({a} - {b}).abs() <= 1e-6_f32)"),
                DriverCmpOp::Ne => format!("(({a} - {b}).abs() > 1e-6_f32)"),
            };
            format!("(if {cmp} {{ {t} }} else {{ {f} }})")
        }
    }
}

fn emit_driver_call_rust(func: DriverFunc, ea: Vec<String>) -> String {
    let get = |i: usize| ea.get(i).cloned().unwrap_or_else(|| "0.0_f32".to_string());
    match func {
        DriverFunc::Min => ea
            .into_iter()
            .reduce(|acc, x| format!("({acc}).min({x})"))
            .unwrap_or_else(|| "0.0_f32".to_string()),
        DriverFunc::Max => ea
            .into_iter()
            .reduce(|acc, x| format!("({acc}).max({x})"))
            .unwrap_or_else(|| "0.0_f32".to_string()),
        DriverFunc::Clamp => {
            let (x, lo, hi) = (get(0), get(1), get(2));
            format!("({x}).clamp(({lo}).min({hi}), ({lo}).max({hi}))")
        }
        DriverFunc::Lerp => {
            let (a, b, t) = (get(0), get(1), get(2));
            format!("({a} + ({b} - {a}) * {t})")
        }
        DriverFunc::Abs => format!("({}).abs()", get(0)),
        DriverFunc::Sin => format!("({}).sin()", get(0)),
        DriverFunc::Cos => format!("({}).cos()", get(0)),
        DriverFunc::Tan => format!("({}).tan()", get(0)),
        DriverFunc::Sqrt => format!("({}).max(0.0_f32).sqrt()", get(0)),
        DriverFunc::Floor => format!("({}).floor()", get(0)),
        DriverFunc::Ceil => format!("({}).ceil()", get(0)),
        DriverFunc::Round => format!("({}).round()", get(0)),
        DriverFunc::Exp => format!("({}).exp()", get(0)),
        DriverFunc::Log => {
            let x = get(0);
            format!("(if {x} > 0.0_f32 {{ ({x}).ln() }} else {{ 0.0_f32 }})")
        }
        DriverFunc::Radians => format!("({}).to_radians()", get(0)),
        DriverFunc::Degrees => format!("({}).to_degrees()", get(0)),
    }
}
