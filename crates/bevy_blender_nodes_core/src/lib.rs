#![doc = include_str!("../README.md")]

pub mod blender_hash;
pub mod curve_mesh;
pub mod curves;
pub mod distribute;
pub mod domain;
pub mod grid;
pub mod image_sample;
pub mod importers;
pub mod math_ops;
pub mod matrix_ops;
pub mod names;
pub mod primitives;
pub mod rotations;
pub mod scale_elements;
pub mod strings;
pub mod text;
pub mod triangulate;
pub mod volume;
pub use triangulate::QuadSplit;

/// Version of the interface between generated plugins and this runtime.
///
/// A generated plugin records the version it was written for and does not compile against another
/// one. Raise it with every change to the generated code or to a function that code calls, even
/// when old plugins would still compile.
pub const CODEGEN_VERSION: u32 = 2;

pub use blender_hash::{
    hash_uint, hash_uint2, hash_uint2_to_unit_f32, hash_uint3, hash_uint4, perlin_3d,
    perlin_fbm_3d, perlin_fbm_color_3d, random_value_bool, random_value_float, random_value_int,
    random_value_vec3, white_noise_3d,
};
pub use curve_mesh::{curve_to_mesh, curve_to_points, mesh_to_points};
pub use curves::ops::{
    CurveNormalMode, CurveType, FillMode, FillRule, FilletMode, HandleSide, HandleType,
    NurbsKnotsMode, QuadMode,
};
pub use curves::{CurveSample, EvaluatedCurve, EvaluatedSpline};
pub use distribute::{DistributeMode, DistributeOptions, distribute_points_on_faces};
pub use domain::{
    AccumulateMode, AttrColumn, AttrValue, AttributeFilterSpec, AttributeStats, BaryMix,
    CollectionEdits, ColumnMemo, DeleteMode, FieldCtx, FieldMemo, FieldStatOp, FieldValueType,
    GeoData, GeometryComponent, InstanceSource, MergeDistanceMode, PlacedInstance, PointTable,
    ProximityOutput, ProximityResult, ProximityTarget, RaycastHit, RaycastInterp, RaycastOutput,
    RenameAttrMode, TransferDomainIds, TransferPatternMode, UvPackMethod, UvTangentMethod,
    UvUnwrapMethod, convex_hull, convex_hull_points, set_mesh_normal_free,
    set_mesh_normal_sharpness, set_mesh_normal_tangent_space,
};
pub use math_ops::{
    BlenderMathOp, BlenderVecMathOp, BooleanMathOp, CompareOp, IntegerMathOp, blend_alpha,
    eval_blender_math, eval_blender_vec_math, eval_boolean_math, eval_compare_f32,
    eval_integer_math,
};
pub use matrix_ops::{
    align_euler_to_vector, blackbody_temperature_to_rgb, combine_matrix, combine_transform,
    hash_string_u32, hash_value_color, hash_value_float, hash_value_int, hash_value_mat4,
    hash_value_quat, hash_value_string, hash_value_vec3, invert_matrix, mat3_to_euler_xyz,
    matrix_determinant, matrix_multiply, matrix_svd, menu_tag, normalized_mat3_to_quat_safe,
    project_point, quaternion_to_rotation, radial_tiling, rotate_euler, rotation_to_axis_angle,
    rotation_to_quaternion_elem, separate_matrix_element, separate_transform, transform_direction,
    transform_point, transpose_matrix,
};
pub use primitives::{
    CircleFillType, CoordSpace, TriangulatedMeshPart, extrude_faces, flip_faces, merge_by_distance,
    mesh_circle, mesh_cone, mesh_cube, mesh_cylinder, mesh_grid, mesh_ico_sphere, mesh_line,
    mesh_uv_sphere, polygon_normal, recompute_vertex_normals, scale_elements_faces,
    set_material_index, set_shade_smooth, subdivide_mesh,
};
pub use rotations::{
    AlignAxis, AlignPivot, VectorRotateMode, align_rotation_to_vector,
    align_rotation_to_vector_z_auto, axes_to_rotation, basis_blender_to_bevy, bevy_pos_to_blender,
    blender_dir_to_bevy, blender_mat4_to_bevy_trs, blender_matrix_to_bevy_transform,
    blender_pos_to_bevy, euler_xyz_to_mat3, euler_xyz_to_quat, quat_to_euler_xyz, rotate_rotation,
    vector_rotate, vector_rotate_euler_xyz, zup_trs_to_mat4,
};
