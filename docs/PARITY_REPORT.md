# Blender Upstream Parity Report

Automated parity scoreboard running upstream **Blender `v5.2.0`** test suites against `geo-bevy`.

> **Re-run:** `PYTHONDONTWRITEBYTECODE=1 python3 tools/check_blender_parity.py --blender-src /path/to/blender --cache-dir /path/to/cache --work-dir /path/to/work --flatpak`

## 1. Executive Summary

| Suite | Total | ✅ PASS | ⚠️ XFAIL_COMPARE (Parity Bug) | 🟡 XFAIL_UNSUPPORTED (Validate) | 🟠 XFAIL_UNSUPPORTED (Export) | ⚪ SKIP | Pass / Runnable |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Geometry Nodes** | 387 | **76** | 122 | 143 | 39 | 7 | **76/198 (38.4%)** |
| **Shader Nodes** | 134 | **60** | 19 | 46 | 1 | 8 | **60/79 (75.9%)** |

## 2. Geometry Nodes Breakdown by Blender Directory

| Category | Total | ✅ PASS | ⚠️ XFAIL_COMPARE | 🟡 Validate Unsup. | 🟠 Export Unsup. | ⚪ SKIP |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `155953-sim-cache-foreach-path` | 1 | 0 | 0 | 0 | 0 | 1 |
| `attributes` | 15 | 4 | 8 | 2 | 1 | 0 |
| `closure` | 11 | 5 | 4 | 2 | 0 | 0 |
| `curve_primitives` | 7 | 1 | 6 | 0 | 0 | 0 |
| `curves` | 38 | 9 | 14 | 11 | 4 | 0 |
| `curves/interpolate_curves` | 6 | 0 | 0 | 3 | 3 | 0 |
| `empty_object` | 1 | 0 | 0 | 0 | 1 | 0 |
| `essentials` | 2 | 0 | 0 | 1 | 1 | 0 |
| `foreach_geometry_element_zone` | 11 | 3 | 7 | 0 | 1 | 0 |
| `geometry` | 29 | 5 | 8 | 14 | 2 | 0 |
| `grease_pencil` | 2 | 0 | 0 | 0 | 2 | 0 |
| `import` | 7 | 6 | 1 | 0 | 0 | 0 |
| `instance` | 7 | 1 | 3 | 1 | 2 | 0 |
| `list` | 7 | 0 | 4 | 3 | 0 | 0 |
| `mesh` | 33 | 4 | 16 | 8 | 5 | 0 |
| `mesh/bevel` | 78 | 0 | 0 | 77 | 1 | 0 |
| `mesh/boolean` | 3 | 0 | 0 | 3 | 0 | 0 |
| `mesh/extrude` | 30 | 2 | 14 | 3 | 11 | 0 |
| `mesh/split_edges` | 9 | 0 | 9 | 0 | 0 | 0 |
| `mesh/subdivision` | 7 | 0 | 6 | 0 | 1 | 0 |
| `mesh/triangulate` | 6 | 0 | 5 | 0 | 1 | 0 |
| `mesh_primitives` | 12 | 12 | 0 | 0 | 0 | 0 |
| `physics_solver` | 6 | 0 | 0 | 0 | 0 | 6 |
| `points` | 3 | 1 | 2 | 0 | 0 | 0 |
| `repeat_zone` | 8 | 7 | 1 | 0 | 0 | 0 |
| `simulation` | 7 | 3 | 3 | 0 | 1 | 0 |
| `texture` | 5 | 4 | 0 | 1 | 0 | 0 |
| `utilities` | 23 | 9 | 7 | 5 | 2 | 0 |
| `vector` | 4 | 0 | 4 | 0 | 0 | 0 |
| `volume` | 9 | 0 | 0 | 9 | 0 | 0 |

## 3. Shader Nodes Breakdown by Blender Directory

| Category | Total | ✅ PASS | ⚠️ XFAIL_COMPARE | 🟡 Validate Unsup. | 🟠 Export Unsup. | ⚪ SKIP |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `attributes` | 5 | 1 | 0 | 4 | 0 | 0 |
| `displacement` | 21 | 13 | 0 | 8 | 0 | 0 |
| `principled_bsdf` | 15 | 13 | 0 | 2 | 0 | 0 |
| `shader` | 51 | 31 | 5 | 14 | 1 | 0 |
| `texture` | 42 | 2 | 14 | 18 | 0 | 8 |

## 4. Known Parity Divergences (`XFAIL_COMPARE`: 141)

Tests that export, validate, and evaluate cleanly in `geo-bevy`, but diverge from Blender's ground-truth oracle:

| Suite | Test ID | Blender Comparison / Divergence Detail |
| --- | --- | --- |
| geo | `attributes/attribute_clamp` | The sets of attribute ids are different |
| geo | `attributes/attribute_curve_map` | The sets of attribute ids are different |
| geo | `attributes/attribute_map_range` | The sets of attribute ids are different |
| geo | `attributes/blur_attribute` | Some values of the face attributes are different |
| geo | `attributes/modifier_write_to_position` | Some values of the point attributes are different |
| geo | `attributes/rename_attribute` | The sets of attribute ids are different |
| geo | `attributes/transfer_attribute` | Some values of the point attributes are different |
| geo | `attributes/write_to_vertex_group_simple` | The sets of attribute ids are different |
| geo | `closure/capture_anonymous_attribute` | Some values of the point attributes are different |
| geo | `closure/closure_to_list_anonymous_attributes` | Some values of the point attributes are different |
| geo | `closure/output_anonymous_attribute` | Some values of the point attributes are different |
| geo | `closure/recursive_closure` | Some values of the point attributes are different |
| geo | `curve_primitives/curve_circle` | The sets of attribute ids are different |
| geo | `curve_primitives/curve_line` | The sets of attribute ids are different |
| geo | `curve_primitives/quadratic_bezier` | The sets of attribute ids are different |
| geo | `curve_primitives/quadrilateral` | The sets of attribute ids are different |
| geo | `curve_primitives/spiral` | The sets of attribute ids are different |
| geo | `curve_primitives/star` | The sets of attribute ids are different |
| geo | `curves/curve_length` | The sets of attribute ids are different |
| geo | `curves/curve_resample` | The sets of attribute ids are different |
| geo | `curves/curve_subdivide` | The sets of attribute ids are different |
| geo | `curves/curve_to_mesh` | The sets of attribute ids are different |
| geo | `curves/curve_to_mesh_simple_caps` | The number of points is different |
| geo | `curves/curve_to_points` | Some values of the point attributes are different |
| geo | `curves/curve_trim` | The sets of attribute ids are different |
| geo | `curves/fill_non_cyclic` | The geometries are the same up to a change of indices |
| geo | `curves/fillet_bezier_and_cyclic` | The number of points is different |
| geo | `curves/mesh_to_curve` | The sets of attribute ids are different |
| geo | `curves/normals_free_normal_input` | The number of points is different |
| geo | `curves/normals_free_nurbs` | The number of points is different |
| geo | `curves/reverse_bezier_curves` | The geometries are the same up to a change of indices |
| geo | `curves/tangents_robust` | The sets of attribute ids are different |
| geo | `foreach_geometry_element_zone/attribute_propagation` | The sets of attribute ids are different |
| geo | `foreach_geometry_element_zone/empty_zones` | Some values of the point attributes are different |
| geo | `foreach_geometry_element_zone/multiple_components` | Some values of the point attributes are different |
| geo | `foreach_geometry_element_zone/propagate_in_zone` | The sets of attribute ids are different |
| geo | `foreach_geometry_element_zone/selection` | The number of points is different |
| geo | `foreach_geometry_element_zone/simple_plexus` | The number of points is different |
| geo | `foreach_geometry_element_zone/stars` | The sets of attribute ids are different |
| geo | `geometry/delete_geometry_propogate_corner_attribute` | The sets of attribute ids are different |
| geo | `geometry/duplicate_elements_mesh_edges` | The sets of attribute ids are different |
| geo | `geometry/duplicate_elements_mesh_faces` | The sets of attribute ids are different |
| geo | `geometry/duplicate_elements_mesh_points` | The sets of attribute ids are different |
| geo | `geometry/duplicate_elements_pointcloud_points` | The number of points is different |
| geo | `geometry/merge_by_distance_distribute_points` | The number of points is different |
| geo | `geometry/realize_instances_materials` | Some attributes with the same name have different types |
| geo | `geometry/set_id` | Some values of the point attributes are different |
| geo | `import/import_obj` | The sets of attribute ids are different |
| geo | `instance/instance_on_points` | The number of points is different |
| geo | `instance/instance_on_points_in_instances` | The number of points is different |
| geo | `instance/instance_to_points` | The sets of attribute ids are different |
| geo | `list/basic_eval` | Some values of the point attributes are different |
| geo | `list/get_item_dynamic` | Some values of the point attributes are different |
| geo | `list/sort_reverse_list` | The number of points is different |
| geo | `list/to_single_value` | Some values of the point attributes are different |
| geo | `mesh/dual_mesh_non_manifold_vert` | The sets of attribute ids are different |
| geo | `mesh/dual_mesh_suzanne` | Some attributes with the same name have different types |
| geo | `mesh/edge_angle` | Some values of the point attributes are different |
| geo | `mesh/edge_angle_signed_big_face` | The sets of attribute ids are different |
| geo | `mesh/edge_neighbors` | Some values of the point attributes are different |
| geo | `mesh/edge_split` | The geometries are the same up to a change of indices |
| geo | `mesh/edge_vertices` | Some values of the edge attributes are different |
| geo | `mesh/extrude/edge_from_loose_edges_1` | The sets of attribute ids are different |
| geo | `mesh/extrude/face_extrude_and_scale` | The number of points is different |
| geo | `mesh/extrude/face_individual_selection_propagation_1` | The sets of attribute ids are different |
| geo | `mesh/extrude/face_individual_selection_propagation_2` | The sets of attribute ids are different |
| geo | `mesh/extrude/face_individual_selection_propagation_3` | The sets of attribute ids are different |
| geo | `mesh/extrude/face_not_even_set_material` | The number of points is different |
| geo | `mesh/extrude/face_selection_propagation_1` | The sets of attribute ids are different |
| geo | `mesh/extrude/face_selection_propagation_2` | The sets of attribute ids are different |
| geo | `mesh/extrude/face_selection_propagation_3` | The sets of attribute ids are different |
| geo | `mesh/extrude/faces_corner_interpolation` | The sets of attribute ids are different |
| geo | `mesh/extrude/flip_faces` | The geometries are the same up to a change of indices |
| geo | `mesh/extrude/indivudual_corner_color_propagate` | The number of points is different |
| geo | `mesh/extrude/loose_edge_vert_extrude` | Some values of the point attributes are different |
| geo | `mesh/extrude/sphere_set_material` | The number of points is different |
| geo | `mesh/face_group_boundaries` | The number of points is different |
| geo | `mesh/face_is_planar` | Some values of the point attributes are different |
| geo | `mesh/material_selection` | The number of points is different |
| geo | `mesh/mesh_island_random_color` | The sets of attribute ids are different |
| geo | `mesh/mesh_topology` | Some values of the point attributes are different |
| geo | `mesh/offset_corner_in_face_invalid_inputs` | The sets of attribute ids are different |
| geo | `mesh/sample_nearest_mesh` | The number of points is different |
| geo | `mesh/split_edges/cube` | The geometries are the same up to a change of indices |
| geo | `mesh/split_edges/deduplication` | The number of points is different |
| geo | `mesh/split_edges/edge_fan` | The geometries are the same up to a change of indices |
| geo | `mesh/split_edges/loose_edges` | The number of points is different |
| geo | `mesh/split_edges/ngons` | Some values of the edge attributes are different |
| geo | `mesh/split_edges/partial_selection` | The number of points is different |
| geo | `mesh/split_edges/triangles` | Some values of the point attributes are different |
| geo | `mesh/split_edges/ugly_cube` | The edge topology is different |
| geo | `mesh/split_edges/vertex_groups` | The number of points is different |
| geo | `mesh/subdivision/color_attribute` | The sets of attribute ids are different |
| geo | `mesh/subdivision/crease_duplicated` | Some values of the edge attributes are different |
| geo | `mesh/subdivision/loose_verts_edges` | The sets of attribute ids are different |
| geo | `mesh/subdivision/subdivide` | Some values of the edge attributes are different |
| geo | `mesh/subdivision/subdivision_surface` | The sets of attribute ids are different |
| geo | `mesh/subdivision/vertex_groups` | The sets of attribute ids are different |
| geo | `mesh/triangulate/mixed` | The number of points is different |
| geo | `mesh/triangulate/more_deduplication` | Some values of the point attributes are different |
| geo | `mesh/triangulate/ngons` | Some values of the point attributes are different |
| geo | `mesh/triangulate/quads_modes` | Some values of the point attributes are different |
| geo | `mesh/triangulate/quads_selection` | The number of edges is different |
| geo | `mesh/triangulate_deduplication` | The edge topology is different |
| geo | `mesh/vertex_neighbors` | Some values of the point attributes are different |
| geo | `points/point_distribute` | The number of points is different |
| geo | `points/point_instance` | Some attributes with the same name have different types |
| geo | `repeat_zone/anonymous_attribute` | Some values of the point attributes are different |
| geo | `simulation/index_of_nearest` | Some values of the point attributes are different |
| geo | `simulation/simple_attribute` | Some values of the point attributes are different |
| geo | `simulation/simple_particles` | The sets of attribute ids are different |
| geo | `utilities/field_on_domain_demo` | Some values of the point attributes are different |
| geo | `utilities/index_switch` | The number of points is different |
| geo | `utilities/invalid_trees` | The number of points is different |
| geo | `utilities/join_bundle` | The number of points is different |
| geo | `utilities/math_add` | The sets of attribute ids are different |
| geo | `utilities/math_matrix_svd` | Some values of the point attributes are different |
| geo | `utilities/wrong_tree_type` | The sets of attribute ids are different |
| geo | `vector/combine_xyz` | The sets of attribute ids are different |
| geo | `vector/radial_tiling` | Some values of the edge attributes are different |
| geo | `vector/vector_map_range` | The sets of attribute ids are different |
| geo | `vector/vector_map_range_plane` | The sets of attribute ids are different |
| shader | `shader/hsv` | Shader channel mismatch (max_diff=2.88619 at Values higher than 1.0[0].emission_color.B (got=5.83345, cycles=2.94726)) |
| shader | `shader/invert` | Shader channel mismatch (max_diff=0.16216 at Invert Colours brighter than 1.0[0].emission_color.G (got=0.09385, cycles=0.25601)) |
| shader | `shader/mix_color` | Shader channel mismatch (max_diff=5038.41299 at Divide[0].emission_color.G (got=2.06065, cycles=5040.47363)) |
| shader | `shader/normal_map_transform` | Shader channel mismatch (max_diff=0.42456 at Material[1].emission_color.G (got=0.00000, cycles=0.42456)) |
| shader | `shader/texture_coordinate_object_with_reference` | Shader channel mismatch (max_diff=0.87017 at Object[2].emission_color.B (got=0.90909, cycles=0.03892)) |
| shader | `texture/image` | Shader channel mismatch (max_diff=0.23398 at Tube[3].emission_color.G (got=0.21404, cycles=0.44802)) |
| shader | `texture/musgrave_fbm_36` | Shader channel mismatch (max_diff=8.64705 at Low Lacunarity[2].emission_color.R (got=0.40639, cycles=9.05344)) |
| shader | `texture/musgrave_hetero_terrain_36` | Shader channel mismatch (max_diff=2.86378 at Low Lacunarity[1].emission_color.R (got=0.56135, cycles=3.42513)) |
| shader | `texture/musgrave_hybrid_multifractal_36` | Shader channel mismatch (max_diff=1.46131 at Negative Offset[1].emission_color.R (got=0.58420, cycles=-0.87711)) |
| shader | `texture/musgrave_multifractal_36` | Shader channel mismatch (max_diff=8.79857 at Low Lacunarity[2].emission_color.R (got=0.40639, cycles=9.20496)) |
| shader | `texture/musgrave_ridged_multifractal_36` | Shader channel mismatch (max_diff=0.58631 at Musgrave Ridged Multifractal - 1D[3].emission_color.R (got=0.58865, cycles=0.00234)) |
| shader | `texture/noise` | Shader channel mismatch (max_diff=0.32618 at Noise - 1D Color[3].emission_color.G (got=0.35938, cycles=0.68555)) |
| shader | `texture/noise_lacunarity` | Shader channel mismatch (max_diff=1.67547 at Noise - 1D Color[2].emission_color.B (got=0.68264, cycles=-0.99283)) |
| shader | `texture/wave_bands_saw` | Shader channel mismatch (max_diff=0.94388 at Distortion Detail Color[3].emission_color.R (got=0.02144, cycles=0.96532)) |
| shader | `texture/wave_bands_sine` | Shader channel mismatch (max_diff=0.95015 at Distortion Color[1].emission_color.R (got=0.04617, cycles=0.99632)) |
| shader | `texture/wave_bands_triangle` | Shader channel mismatch (max_diff=0.88776 at Distortion Detail Color[3].emission_color.R (got=0.95712, cycles=0.06936)) |
| shader | `texture/wave_rings_saw` | Shader channel mismatch (max_diff=0.85750 at Y test Color[3].emission_color.R (got=0.96875, cycles=0.11124)) |
| shader | `texture/wave_rings_sine` | Shader channel mismatch (max_diff=0.84900 at Distortion Color[2].emission_color.R (got=0.14622, cycles=0.99521)) |
| shader | `texture/wave_rings_triangle` | Shader channel mismatch (max_diff=0.88776 at Z test Color[3].emission_color.R (got=0.93749, cycles=0.04974)) |

## 5. Passing Upstream Blender Tests (136)

| Suite | Test ID | Oracle Result |
| --- | --- | --- |
| geo | `attributes/attribute_statistics` | Same |
| geo | `attributes/capture_attribute_selection` | Same |
| geo | `attributes/remove_named_attribute` | Same |
| geo | `attributes/single_value_with_selection` | Same |
| geo | `closure/bad_closure_signature` | Same |
| geo | `closure/capture_group_inputs_directly` | Same |
| geo | `closure/closure_capture_geometry` | Same |
| geo | `closure/field_pass_through` | Same |
| geo | `closure/pass_through` | Same |
| geo | `curve_primitives/bezier_segment` | Same |
| geo | `curves/curve_to_points_spiral` | Same |
| geo | `curves/fillet_three_point` | Same |
| geo | `curves/knot_structure` | Same |
| geo | `curves/many_nurbs_curves` | Same |
| geo | `curves/primitive_arc` | Same |
| geo | `curves/primitive_circle` | Same |
| geo | `curves/primitive_quadrilateral` | Same |
| geo | `curves/set_curve_handles` | Same |
| geo | `curves/trim_single_point_last` | Same |
| geo | `foreach_geometry_element_zone/attribute_processing` | Same |
| geo | `foreach_geometry_element_zone/iteration_domains` | Same |
| geo | `foreach_geometry_element_zone/mixed_outputs` | Same |
| geo | `geometry/bounding_box_suzanne` | Same |
| geo | `geometry/domain_size` | Same |
| geo | `geometry/join_geometry_suzanne_cube` | Same |
| geo | `geometry/realize_instances_two_curves` | Same |
| geo | `geometry/sort_elements` | Same |
| geo | `import/import_csv_dash_separated` | Same |
| geo | `import/import_csv_int_and_float` | Same |
| geo | `import/import_csv_random_floats` | Same |
| geo | `import/import_csv_simple` | Same |
| geo | `import/import_ply` | Same |
| geo | `import/import_stl` | Same |
| geo | `instance/realize_instances_selection` | Same |
| geo | `mesh/dual_mesh_flipped_normals` | Same |
| geo | `mesh/extrude/edge_face_propagation` | Same |
| geo | `mesh/extrude/plane_face_region` | Same |
| geo | `mesh/face_area` | Same |
| geo | `mesh/face_neighbors` | Same |
| geo | `mesh/triangulate` | Same |
| geo | `mesh_primitives/cone` | Same |
| geo | `mesh_primitives/cube` | Same |
| geo | `mesh_primitives/cuboid` | Same |
| geo | `mesh_primitives/cuboid_long_z` | Same |
| geo | `mesh_primitives/cuboid_plane` | Same |
| geo | `mesh_primitives/cylinder` | Same |
| geo | `mesh_primitives/grid` | Same |
| geo | `mesh_primitives/icosphere` | Same |
| geo | `mesh_primitives/mesh_circle_empty` | Same |
| geo | `mesh_primitives/mesh_circle_fill` | Same |
| geo | `mesh_primitives/mesh_line` | Same |
| geo | `mesh_primitives/uv_sphere` | Same |
| geo | `points/points_to_curves` | Same |
| geo | `repeat_zone/anonymous_attribute_border_link` | Same |
| geo | `repeat_zone/anonymous_attribute_border_link_output` | Same |
| geo | `repeat_zone/anonymous_attribute_empty_repeat` | Same |
| geo | `repeat_zone/anonymous_attribute_inside_created` | Same |
| geo | `repeat_zone/crash_T114442` | Same |
| geo | `repeat_zone/dangling_reroute_input` | Same |
| geo | `repeat_zone/fibonacci_sequence` | Same |
| geo | `simulation/rotating_cube` | Same |
| geo | `simulation/two_simulations` | Same |
| geo | `simulation/value_only` | Same |
| geo | `texture/texture_gradient` | Same |
| geo | `texture/texture_gradient_diagonal` | Same |
| geo | `texture/texture_gradient_linear` | Same |
| geo | `texture/texture_gradient_quadratic` | Same |
| geo | `utilities/accumulate_field_column_grid` | Same |
| geo | `utilities/bundle_items` | Same |
| geo | `utilities/find_in_string` | Same |
| geo | `utilities/menu_switch_no_unnecessary_evaluation` | Same |
| geo | `utilities/menu_switch_variations` | Same |
| geo | `utilities/nan_value` | Same |
| geo | `utilities/reverse_string` | Same |
| geo | `utilities/switch` | Same |
| geo | `utilities/trim_string` | Same |
| shader | `attributes/attribute_default_color` | Same (max_diff=0.00e+00) |
| shader | `displacement/both_displacement` | Same (max_diff=1.19e-08) |
| shader | `displacement/both_displacement_corner_normals` | Same (max_diff=1.19e-08) |
| shader | `displacement/both_displacement_image` | Same (max_diff=1.19e-08) |
| shader | `displacement/bump_glass` | Same (max_diff=4.77e-08) |
| shader | `displacement/bump_glossy` | Same (max_diff=1.19e-08) |
| shader | `displacement/compare_bump` | Same (max_diff=1.19e-08) |
| shader | `displacement/displacement_corner_normals` | Same (max_diff=2.74e-08) |
| shader | `displacement/displacement_flat_shading` | Same (max_diff=1.19e-08) |
| shader | `displacement/displacement_flat_smooth_shading` | Same (max_diff=1.92e-08) |
| shader | `displacement/true_displacement` | Same (max_diff=1.19e-08) |
| shader | `displacement/true_displacement_image` | Same (max_diff=1.19e-08) |
| shader | `displacement/true_displacement_scaled` | Same (max_diff=1.19e-08) |
| shader | `displacement/true_displacement_scaled_shared` | Same (max_diff=1.19e-08) |
| shader | `principled_bsdf/principled_bsdf_coat` | Same (max_diff=4.77e-08) |
| shader | `principled_bsdf/principled_bsdf_coat_zero_weight` | Same (max_diff=4.77e-08) |
| shader | `principled_bsdf/principled_bsdf_default` | Same (max_diff=4.77e-08) |
| shader | `principled_bsdf/principled_bsdf_emission` | Same (max_diff=4.77e-08) |
| shader | `principled_bsdf/principled_bsdf_metallic` | Same (max_diff=4.77e-08) |
| shader | `principled_bsdf/principled_bsdf_sheen` | Same (max_diff=4.77e-08) |
| shader | `principled_bsdf/principled_bsdf_specular` | Same (max_diff=2.38e-08) |
| shader | `principled_bsdf/principled_bsdf_subsurface` | Same (max_diff=4.77e-08) |
| shader | `principled_bsdf/principled_bsdf_thin_glass` | Same (max_diff=2.91e-08) |
| shader | `principled_bsdf/principled_bsdf_thin_subsurface` | Same (max_diff=7.81e-10) |
| shader | `principled_bsdf/principled_bsdf_thinfilm_metallic` | Same (max_diff=4.77e-08) |
| shader | `principled_bsdf/principled_bsdf_thinfilm_reflection` | Same (max_diff=4.77e-08) |
| shader | `principled_bsdf/principled_bsdf_transmission` | Same (max_diff=4.77e-08) |
| shader | `shader/constant_fold` | Same (max_diff=9.54e-07) |
| shader | `shader/emission` | Same (max_diff=1.19e-08) |
| shader | `shader/float_math` | Same (max_diff=1.00e-07) |
| shader | `shader/fresnel_layer_weight` | Same (max_diff=1.21e-08) |
| shader | `shader/glossy_normal_map` | Same (max_diff=1.19e-08) |
| shader | `shader/holdout` | Same (max_diff=1.19e-08) |
| shader | `shader/input_boolean` | Same (max_diff=0.00e+00) |
| shader | `shader/input_integer` | Same (max_diff=0.00e+00) |
| shader | `shader/input_vector` | Same (max_diff=0.00e+00) |
| shader | `shader/input_vector_bsdf` | Same (max_diff=1.19e-08) |
| shader | `shader/material_output_selection` | Same (max_diff=0.00e+00) |
| shader | `shader/menu` | Same (max_diff=2.98e-09) |
| shader | `shader/menu_switch` | Same (max_diff=2.98e-09) |
| shader | `shader/node_group_color` | Same (max_diff=2.85e-08) |
| shader | `shader/node_group_float` | Same (max_diff=1.19e-08) |
| shader | `shader/normal_map_displaced` | Same (max_diff=1.19e-08) |
| shader | `shader/normal_mapping_light_leak` | Same (max_diff=4.77e-08) |
| shader | `shader/rgb_curves_input_0.5` | Same (max_diff=2.98e-09) |
| shader | `shader/rgb_curves_input_1.2` | Same (max_diff=2.98e-09) |
| shader | `shader/rgb_curves_input_2.0_extrapolate` | Same (max_diff=3.82e-09) |
| shader | `shader/rgb_curves_input_neg_0.5` | Same (max_diff=2.98e-09) |
| shader | `shader/rgb_curves_input_neg_1.2` | Same (max_diff=2.98e-09) |
| shader | `shader/rgb_curves_input_neg_2.0_extrapolate` | Same (max_diff=3.82e-09) |
| shader | `shader/scene_time` | Same (max_diff=9.16e-11) |
| shader | `shader/texture_coordinate_camera` | Same (max_diff=2.19e-08) |
| shader | `shader/texture_coordinate_generated` | Same (max_diff=1.81e-08) |
| shader | `shader/texture_coordinate_object` | Same (max_diff=1.03e-08) |
| shader | `shader/texture_coordinate_reflection` | Same (max_diff=1.19e-08) |
| shader | `shader/texture_coordinate_uv` | Same (max_diff=1.81e-08) |
| shader | `shader/texture_coordinate_window` | Same (max_diff=1.19e-08) |
| shader | `shader/vector_math` | Same (max_diff=4.77e-08) |
| shader | `texture/checker` | Same (max_diff=2.85e-08) |
| shader | `texture/gradient` | Same (max_diff=2.89e-08) |
