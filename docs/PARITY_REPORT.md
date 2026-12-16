# Blender Upstream Parity Report

Automated parity scoreboard running upstream **Blender `v5.2.0`** test suites against `geo-bevy`.

> **Re-run:** `PYTHONDONTWRITEBYTECODE=1 python3 tools/check_blender_parity.py --blender-src /path/to/blender --cache-dir /path/to/cache --work-dir /path/to/work --flatpak`

## 1. Executive Summary

| Suite | Total | ✅ PASS | ⚠️ XFAIL_COMPARE (Parity Bug) | 🟡 XFAIL_UNSUPPORTED (Validate) | 🟠 XFAIL_UNSUPPORTED (Export) | ⚪ SKIP | Pass / Runnable |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Geometry Nodes** | 387 | **18** | 44 | 274 | 44 | 7 | **18/62 (29.0%)** |
| **Shader Nodes** | 134 | **19** | 2 | 112 | 1 | 0 | **19/21 (90.5%)** |

## 2. Geometry Nodes Breakdown by Blender Directory

| Category | Total | ✅ PASS | ⚠️ XFAIL_COMPARE | 🟡 Validate Unsup. | 🟠 Export Unsup. | ⚪ SKIP |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `155953-sim-cache-foreach-path` | 1 | 0 | 0 | 0 | 0 | 1 |
| `attributes` | 15 | 2 | 5 | 7 | 1 | 0 |
| `closure` | 11 | 0 | 0 | 11 | 0 | 0 |
| `curve_primitives` | 7 | 1 | 0 | 6 | 0 | 0 |
| `curves` | 38 | 2 | 7 | 20 | 9 | 0 |
| `curves/interpolate_curves` | 6 | 0 | 0 | 3 | 3 | 0 |
| `empty_object` | 1 | 0 | 0 | 0 | 1 | 0 |
| `essentials` | 2 | 0 | 0 | 1 | 1 | 0 |
| `foreach_geometry_element_zone` | 11 | 0 | 0 | 10 | 1 | 0 |
| `geometry` | 29 | 2 | 6 | 19 | 2 | 0 |
| `grease_pencil` | 2 | 0 | 0 | 0 | 2 | 0 |
| `import` | 7 | 0 | 0 | 7 | 0 | 0 |
| `instance` | 7 | 0 | 1 | 4 | 2 | 0 |
| `list` | 7 | 0 | 1 | 6 | 0 | 0 |
| `mesh` | 33 | 2 | 9 | 17 | 5 | 0 |
| `mesh/bevel` | 78 | 0 | 0 | 77 | 1 | 0 |
| `mesh/boolean` | 3 | 0 | 0 | 3 | 0 | 0 |
| `mesh/extrude` | 30 | 0 | 1 | 18 | 11 | 0 |
| `mesh/split_edges` | 9 | 0 | 0 | 9 | 0 | 0 |
| `mesh/subdivision` | 7 | 0 | 1 | 5 | 1 | 0 |
| `mesh/triangulate` | 6 | 0 | 1 | 4 | 1 | 0 |
| `mesh_primitives` | 12 | 2 | 1 | 9 | 0 | 0 |
| `physics_solver` | 6 | 0 | 0 | 0 | 0 | 6 |
| `points` | 3 | 0 | 2 | 1 | 0 | 0 |
| `repeat_zone` | 8 | 0 | 3 | 5 | 0 | 0 |
| `simulation` | 7 | 0 | 0 | 6 | 1 | 0 |
| `texture` | 5 | 4 | 0 | 1 | 0 | 0 |
| `utilities` | 23 | 3 | 5 | 13 | 2 | 0 |
| `vector` | 4 | 0 | 1 | 3 | 0 | 0 |
| `volume` | 9 | 0 | 0 | 9 | 0 | 0 |

## 3. Shader Nodes Breakdown by Blender Directory

| Category | Total | ✅ PASS | ⚠️ XFAIL_COMPARE | 🟡 Validate Unsup. | 🟠 Export Unsup. | ⚪ SKIP |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `attributes` | 5 | 0 | 0 | 5 | 0 | 0 |
| `displacement` | 21 | 3 | 0 | 18 | 0 | 0 |
| `principled_bsdf` | 15 | 12 | 1 | 2 | 0 | 0 |
| `shader` | 51 | 4 | 1 | 45 | 1 | 0 |
| `texture` | 42 | 0 | 0 | 42 | 0 | 0 |

## 4. Known Parity Divergences (`XFAIL_COMPARE`: 46)

Tests that export, validate, and evaluate cleanly in `geo-bevy`, but diverge from Blender's ground-truth oracle:

| Suite | Test ID | Blender Comparison / Divergence Detail |
| --- | --- | --- |
| geo | `attributes/attribute_clamp` | The sets of attribute ids are different |
| geo | `attributes/attribute_curve_map` | The sets of attribute ids are different |
| geo | `attributes/attribute_map_range` | The sets of attribute ids are different |
| geo | `attributes/modifier_write_to_position` | Some values of the point attributes are different |
| geo | `attributes/write_to_vertex_group_simple` | The sets of attribute ids are different |
| geo | `curves/curve_to_mesh_simple_caps` | The number of points is different |
| geo | `curves/curve_to_points` | The sets of attribute ids are different |
| geo | `curves/normals_free_normal_input` | The number of points is different |
| geo | `curves/primitive_circle` | The number of points is different |
| geo | `curves/primitive_quadrilateral` | Some values of the point attributes are different |
| geo | `curves/reverse_bezier_curves` | The geometries are the same up to a change of indices |
| geo | `curves/trim_single_point_last` | The sets of attribute ids are different |
| geo | `geometry/bounding_box_suzanne` | Some values of the corner attributes are different |
| geo | `geometry/duplicate_elements_curve_points` | The sets of attribute ids are different |
| geo | `geometry/duplicate_elements_mesh_faces` | The sets of attribute ids are different |
| geo | `geometry/duplicate_elements_mesh_points` | The sets of attribute ids are different |
| geo | `geometry/realize_instances_materials` | Some attributes with the same name have different types |
| geo | `geometry/realize_instances_two_curves` | The geometries are the same up to a change of indices |
| geo | `instance/instance_on_points_in_instances` | The number of points is different |
| geo | `list/to_single_value` | Some values of the point attributes are different |
| geo | `mesh/edge_angle` | Some values of the point attributes are different |
| geo | `mesh/edge_angle_signed_big_face` | The sets of attribute ids are different |
| geo | `mesh/edge_neighbors` | Some values of the point attributes are different |
| geo | `mesh/edge_vertices` | Some values of the edge attributes are different |
| geo | `mesh/extrude/face_extrude_and_scale` | The number of points is different |
| geo | `mesh/face_is_planar` | Some values of the point attributes are different |
| geo | `mesh/mesh_island_random_color` | The sets of attribute ids are different |
| geo | `mesh/offset_corner_in_face_invalid_inputs` | The sets of attribute ids are different |
| geo | `mesh/sample_nearest_mesh` | The number of points is different |
| geo | `mesh/subdivision/subdivide` | The number of edges is different |
| geo | `mesh/triangulate/quads_selection` | The number of edges is different |
| geo | `mesh/vertex_neighbors` | Some values of the point attributes are different |
| geo | `mesh_primitives/mesh_circle_fill` | The geometries are the same up to a change of indices |
| geo | `points/point_distribute` | The number of points is different |
| geo | `points/point_instance` | Some attributes with the same name have different types |
| geo | `repeat_zone/anonymous_attribute_border_link` | The number of points is different |
| geo | `repeat_zone/anonymous_attribute_empty_repeat` | Some values of the point attributes are different |
| geo | `repeat_zone/dangling_reroute_input` | The geometries are the same up to a change of indices |
| geo | `utilities/index_switch` | The number of points is different |
| geo | `utilities/math_add` | The sets of attribute ids are different |
| geo | `utilities/menu_switch_variations` | Some values of the point attributes are different |
| geo | `utilities/nan_value` | The number of points is different |
| geo | `utilities/wrong_tree_type` | The sets of attribute ids are different |
| geo | `vector/combine_xyz` | The sets of attribute ids are different |
| shader | `principled_bsdf/principled_bsdf_thin_glass` | Shader channel mismatch (max_diff=0.65519 at Material.003[0].base_color.R (got=0.21404, cycles=0.86923)) |
| shader | `shader/float_math` | Shader channel mismatch (max_diff=1.00000 at Material.010[0].base_color.R (got=1.00000, cycles=0.00000)) |

## 5. Passing Upstream Blender Tests (37)

| Suite | Test ID | Oracle Result |
| --- | --- | --- |
| geo | `attributes/attribute_statistics` | Same |
| geo | `attributes/single_value_with_selection` | Same |
| geo | `curve_primitives/bezier_segment` | Same |
| geo | `curves/primitive_arc` | Same |
| geo | `curves/set_curve_handles` | Same |
| geo | `geometry/join_geometry_suzanne_cube` | Same |
| geo | `geometry/sort_elements` | Same |
| geo | `mesh/face_area` | Same |
| geo | `mesh/face_neighbors` | Same |
| geo | `mesh_primitives/mesh_circle_empty` | Same |
| geo | `mesh_primitives/mesh_line` | Same |
| geo | `texture/texture_gradient` | Same |
| geo | `texture/texture_gradient_diagonal` | Same |
| geo | `texture/texture_gradient_linear` | Same |
| geo | `texture/texture_gradient_quadratic` | Same |
| geo | `utilities/find_in_string` | Same |
| geo | `utilities/reverse_string` | Same |
| geo | `utilities/trim_string` | Same |
| shader | `displacement/displacement_corner_normals` | Same (max_diff=2.74e-08) |
| shader | `displacement/displacement_flat_shading` | Same (max_diff=1.19e-08) |
| shader | `displacement/displacement_flat_smooth_shading` | Same (max_diff=1.92e-08) |
| shader | `principled_bsdf/principled_bsdf_coat` | Same (max_diff=1.19e-08) |
| shader | `principled_bsdf/principled_bsdf_coat_zero_weight` | Same (max_diff=1.19e-08) |
| shader | `principled_bsdf/principled_bsdf_default` | Same (max_diff=1.19e-08) |
| shader | `principled_bsdf/principled_bsdf_emission` | Same (max_diff=2.38e-08) |
| shader | `principled_bsdf/principled_bsdf_metallic` | Same (max_diff=1.19e-08) |
| shader | `principled_bsdf/principled_bsdf_sheen` | Same (max_diff=2.28e-08) |
| shader | `principled_bsdf/principled_bsdf_specular` | Same (max_diff=5.38e-09) |
| shader | `principled_bsdf/principled_bsdf_subsurface` | Same (max_diff=2.28e-08) |
| shader | `principled_bsdf/principled_bsdf_thin_subsurface` | Same (max_diff=7.81e-10) |
| shader | `principled_bsdf/principled_bsdf_thinfilm_metallic` | Same (max_diff=1.43e-08) |
| shader | `principled_bsdf/principled_bsdf_thinfilm_reflection` | Same (max_diff=1.19e-08) |
| shader | `principled_bsdf/principled_bsdf_transmission` | Same (max_diff=1.40e-08) |
| shader | `shader/holdout` | Same (max_diff=1.19e-08) |
| shader | `shader/normal_map_displaced` | Same (max_diff=1.19e-08) |
| shader | `shader/normal_mapping_light_leak` | Same (max_diff=1.32e-09) |
| shader | `shader/vector_math` | Same (max_diff=3.82e-08) |
