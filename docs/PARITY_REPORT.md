# Blender Upstream Parity Report

Automated parity scoreboard running upstream **Blender `v5.2.0`** test suites against `geo-bevy`.

> **Re-run:** `PYTHONDONTWRITEBYTECODE=1 python3 tools/check_blender_parity.py --blender-src /path/to/blender --cache-dir /path/to/cache --work-dir /path/to/work --flatpak`

## 1. Executive Summary

| Suite | Total | ✅ PASS | ⚠️ XFAIL_COMPARE (Parity Bug) | 🟡 XFAIL_UNSUPPORTED (Validate) | 🟠 XFAIL_UNSUPPORTED (Export) | ⚪ SKIP | Pass / Runnable |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Geometry Nodes** | 387 | **305** | 50 | 12 | 13 | 7 | **305/355 (85.9%)** |
| **Shader Nodes** | 134 | **109** | 0 | 17 | 0 | 8 | **109/109 (100.0%)** |

## 2. Geometry Nodes Breakdown by Blender Directory

| Category | Total | ✅ PASS | ⚠️ XFAIL_COMPARE | 🟡 Validate Unsup. | 🟠 Export Unsup. | ⚪ SKIP |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `155953-sim-cache-foreach-path` | 1 | 0 | 0 | 0 | 0 | 1 |
| `attributes` | 15 | 13 | 1 | 0 | 1 | 0 |
| `closure` | 11 | 9 | 2 | 0 | 0 | 0 |
| `curve_primitives` | 7 | 7 | 0 | 0 | 0 | 0 |
| `curves` | 38 | 32 | 4 | 1 | 1 | 0 |
| `curves/interpolate_curves` | 6 | 4 | 2 | 0 | 0 | 0 |
| `empty_object` | 1 | 0 | 0 | 0 | 1 | 0 |
| `essentials` | 2 | 0 | 1 | 1 | 0 | 0 |
| `foreach_geometry_element_zone` | 11 | 7 | 3 | 0 | 1 | 0 |
| `geometry` | 29 | 16 | 8 | 5 | 0 | 0 |
| `grease_pencil` | 2 | 0 | 0 | 0 | 2 | 0 |
| `import` | 7 | 6 | 1 | 0 | 0 | 0 |
| `instance` | 7 | 5 | 1 | 0 | 1 | 0 |
| `list` | 7 | 4 | 0 | 3 | 0 | 0 |
| `mesh` | 33 | 22 | 7 | 0 | 4 | 0 |
| `mesh/bevel` | 78 | 77 | 0 | 1 | 0 | 0 |
| `mesh/boolean` | 3 | 0 | 3 | 0 | 0 | 0 |
| `mesh/extrude` | 30 | 23 | 7 | 0 | 0 | 0 |
| `mesh/split_edges` | 9 | 8 | 1 | 0 | 0 | 0 |
| `mesh/subdivision` | 7 | 6 | 0 | 0 | 1 | 0 |
| `mesh/triangulate` | 6 | 6 | 0 | 0 | 0 | 0 |
| `mesh_primitives` | 12 | 12 | 0 | 0 | 0 | 0 |
| `physics_solver` | 6 | 0 | 0 | 0 | 0 | 6 |
| `points` | 3 | 3 | 0 | 0 | 0 | 0 |
| `repeat_zone` | 8 | 8 | 0 | 0 | 0 | 0 |
| `simulation` | 7 | 6 | 1 | 0 | 0 | 0 |
| `texture` | 5 | 5 | 0 | 0 | 0 | 0 |
| `utilities` | 23 | 21 | 1 | 0 | 1 | 0 |
| `vector` | 4 | 4 | 0 | 0 | 0 | 0 |
| `volume` | 9 | 1 | 7 | 1 | 0 | 0 |

## 3. Shader Nodes Breakdown by Blender Directory

| Category | Total | ✅ PASS | ⚠️ XFAIL_COMPARE | 🟡 Validate Unsup. | 🟠 Export Unsup. | ⚪ SKIP |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `attributes` | 5 | 1 | 0 | 4 | 0 | 0 |
| `displacement` | 21 | 17 | 0 | 4 | 0 | 0 |
| `principled_bsdf` | 15 | 14 | 0 | 1 | 0 | 0 |
| `shader` | 51 | 47 | 0 | 4 | 0 | 0 |
| `texture` | 42 | 30 | 0 | 4 | 0 | 8 |

## 4. Known Parity Divergences (`XFAIL_COMPARE`: 50)

Tests that export, validate, and evaluate cleanly in `geo-bevy`, but diverge from Blender's ground-truth oracle:

| Suite | Test ID | Blender Comparison / Divergence Detail |
| --- | --- | --- |
| geo | `attributes/bake_anonymous_attribute_reference` | Some values of the point attributes are different |
| geo | `closure/closure_to_list_anonymous_attributes` | Some values of the point attributes are different |
| geo | `closure/passed_in_anonymous_attribute` | Some values of the point attributes are different |
| geo | `curves/curve_to_points` | Some values of the point attributes are different |
| geo | `curves/fill_non_cyclic` | The geometries are the same up to a change of indices |
| geo | `curves/fillet_bezier_and_cyclic` | The number of points is different |
| geo | `curves/interpolate_curves/one_neighbor` | The sets of attribute ids are different |
| geo | `curves/interpolate_curves/separate_groups` | The sets of attribute ids are different |
| geo | `curves/set_handle_position_topology_change` | The sets of attribute ids are different |
| geo | `essentials/array` | The number of points is different |
| geo | `foreach_geometry_element_zone/attribute_propagation` | The sets of attribute ids are different |
| geo | `foreach_geometry_element_zone/multiple_components` | Some values of the point attributes are different |
| geo | `foreach_geometry_element_zone/propagate_in_zone` | Some values of the edge attributes are different |
| geo | `geometry/convex_hull` | The geometries are the same up to a change of indices |
| geo | `geometry/delete_geometry` | The number of points is different |
| geo | `geometry/merge_by_distance` | The number of points is different |
| geo | `geometry/merge_by_distance_distribute_points` | The number of points is different |
| geo | `geometry/merge_geometry` | The number of corners is different |
| geo | `geometry/merge_geometry_simple` | The number of points is different |
| geo | `geometry/raycast` | Some values of the point attributes are different |
| geo | `geometry/set_grid_transform` | The number of points is different |
| geo | `import/import_obj` | The sets of attribute ids are different |
| geo | `instance/realize_instances_depth` | The number of points is different |
| geo | `mesh/boolean/boolean_diff` | Some values of the point attributes are different |
| geo | `mesh/boolean/boolean_intersect` | Some values of the point attributes are different |
| geo | `mesh/boolean/manifold_boolean_diff` | Some values of the face attributes are different |
| geo | `mesh/extrude/edge_corner_propagation` | Some values of the point attributes are different |
| geo | `mesh/extrude/edge_edge_selection_propagation_1` | Some attributes with the same name have different types |
| geo | `mesh/extrude/edge_edge_selection_propagation_2` | Some attributes with the same name have different types |
| geo | `mesh/extrude/random_grid_and_distribute` | Some attributes with the same name have different types |
| geo | `mesh/extrude/region_edge_propagation` | Some values of the point attributes are different |
| geo | `mesh/extrude/simple_random_grid` | Some attributes with the same name have different types |
| geo | `mesh/extrude/vertex_extrude_and_propagate` | Some attributes with the same name have different types |
| geo | `mesh/face_group_boundaries` | The number of points is different |
| geo | `mesh/fill_curve_edges_deduplication` | Some values of the point attributes are different |
| geo | `mesh/material_selection` | Some attributes with the same name have different types |
| geo | `mesh/sample_nearest_mesh` | Some values of the point attributes are different |
| geo | `mesh/sample_nearest_surface` | Some values of the point attributes are different |
| geo | `mesh/sample_uv_surface` | Some values of the point attributes are different |
| geo | `mesh/split_edges/partial_selection` | The number of points is different |
| geo | `mesh/uv_unwrap` | Some values of the corner attributes are different |
| geo | `simulation/anonymous_attribute_through_border` | Some values of the point attributes are different |
| geo | `utilities/invalid_trees` | The number of points is different |
| geo | `volume/clip_grid` | The number of points is different |
| geo | `volume/cube_grid_topology` | The number of points is different |
| geo | `volume/grid_advect` | The number of points is different |
| geo | `volume/grid_dilate` | Some values of the point attributes are different |
| geo | `volume/grid_to_points` | The number of points is different |
| geo | `volume/mesh_to_volume` | The number of points is different |
| geo | `volume/sdf_grid_filtering` | The number of points is different |

## 5. Divergence clusters (23)

`XFAIL_COMPARE` failures grouped by root cause, largest first. Attribute-set clusters list the attributes Blender has that geo-bevy lacks (missing) and the reverse (extra); count clusters list the domains whose sizes differ.

| Suite | Kind | Cluster | Count | Fixtures |
| --- | --- | --- | ---: | --- |
| geo | count | domain POINT, EDGE, FACE, CORNER | 10 | `geometry/merge_by_distance`, `geometry/merge_geometry_simple`, `geometry/set_grid_transform`, `utilities/invalid_trees`, `volume/clip_grid`, `volume/cube_grid_topology`, `volume/grid_advect`, `volume/grid_to_points`, `volume/mesh_to_volume`, `volume/sdf_grid_filtering` |
| geo | value | POINT `position` | 8 | `curves/fill_non_cyclic`, `geometry/convex_hull`, `mesh/boolean/boolean_diff`, `mesh/boolean/boolean_intersect`, `mesh/extrude/edge_corner_propagation`, `mesh/fill_curve_edges_deduplication`, `simulation/anonymous_attribute_through_border`, `volume/grid_dilate` |
| geo | type | .select_edge (POINT:BOOLEAN vs EDGE:BOOLEAN) | 5 | `mesh/extrude/edge_edge_selection_propagation_1`, `mesh/extrude/edge_edge_selection_propagation_2`, `mesh/extrude/random_grid_and_distribute`, `mesh/extrude/simple_random_grid`, `mesh/extrude/vertex_extrude_and_propagate` |
| geo | count | domain POINT, EDGE | 4 | `curves/fillet_bezier_and_cyclic`, `geometry/delete_geometry`, `mesh/face_group_boundaries`, `mesh/split_edges/partial_selection` |
| geo | value | POINT `Col` | 3 | `mesh/sample_nearest_mesh`, `mesh/sample_nearest_surface`, `mesh/sample_uv_surface` |
| geo | attribute set | missing [rest_position] / extra [] | 2 | `curves/interpolate_curves/one_neighbor`, `curves/interpolate_curves/separate_groups` |
| geo | value | POINT `value` | 2 | `attributes/bake_anonymous_attribute_reference`, `closure/passed_in_anonymous_attribute` |
| geo | attribute set | missing [Group] / extra [] | 1 | `instance/realize_instances_depth` |
| geo | attribute set | missing [] / extra [UVMap] | 1 | `curves/set_handle_position_topology_change` |
| geo | attribute set | missing [attr1] / extra [] | 1 | `foreach_geometry_element_zone/attribute_propagation` |
| geo | attribute set | missing [custom_normal, sharp_edge] / extra [] | 1 | `import/import_obj` |
| geo | attribute set | missing [id, instance_index, instance_random] / extra [] | 1 | `essentials/array` |
| geo | count | domain FACE, CORNER | 1 | `geometry/merge_geometry` |
| geo | count | domain POINT | 1 | `geometry/merge_by_distance_distribute_points` |
| geo | type | .select_poly (POINT:BOOLEAN vs FACE:BOOLEAN) | 1 | `mesh/material_selection` |
| geo | value | CORNER `Angle` | 1 | `mesh/uv_unwrap` |
| geo | value | EDGE `top_edge` | 1 | `foreach_geometry_element_zone/propagate_in_zone` |
| geo | value | FACE `material_index` | 1 | `mesh/boolean/manifold_boolean_diff` |
| geo | value | POINT `A` | 1 | `closure/closure_to_list_anonymous_attributes` |
| geo | value | POINT `color` | 1 | `curves/curve_to_points` |
| geo | value | POINT `crease_edge` | 1 | `mesh/extrude/region_edge_propagation` |
| geo | value | POINT `hit_normal` | 1 | `geometry/raycast` |
| geo | value | POINT `idx` | 1 | `foreach_geometry_element_zone/multiple_components` |

## 6. Passing Upstream Blender Tests (414)

| Suite | Test ID | Oracle Result |
| --- | --- | --- |
| geo | `attributes/attribute_clamp` | Same |
| geo | `attributes/attribute_curve_map` | Same |
| geo | `attributes/attribute_map_range` | Same |
| geo | `attributes/attribute_proximity` | Same |
| geo | `attributes/attribute_statistics` | Same |
| geo | `attributes/blur_attribute` | Same |
| geo | `attributes/capture_attribute_selection` | Same |
| geo | `attributes/modifier_write_to_position` | Same |
| geo | `attributes/remove_named_attribute` | Same |
| geo | `attributes/rename_attribute` | Same |
| geo | `attributes/single_value_with_selection` | Same |
| geo | `attributes/transfer_attribute` | Same |
| geo | `attributes/write_to_vertex_group_simple` | Same |
| geo | `closure/bad_closure_signature` | Same |
| geo | `closure/capture_anonymous_attribute` | Same |
| geo | `closure/capture_group_inputs_directly` | Same |
| geo | `closure/closure_capture_geometry` | Same |
| geo | `closure/field_pass_through` | Same |
| geo | `closure/output_anonymous_attribute` | Same |
| geo | `closure/pass_through` | Same |
| geo | `closure/recursive_closure` | Same |
| geo | `closure/simple_closure` | Same |
| geo | `curve_primitives/bezier_segment` | Same |
| geo | `curve_primitives/curve_circle` | Same |
| geo | `curve_primitives/curve_line` | Same |
| geo | `curve_primitives/quadratic_bezier` | Same |
| geo | `curve_primitives/quadrilateral` | Same |
| geo | `curve_primitives/spiral` | Same |
| geo | `curve_primitives/star` | Same |
| geo | `curves/curve_length` | Same |
| geo | `curves/curve_resample` | Same |
| geo | `curves/curve_subdivide` | Same |
| geo | `curves/curve_to_mesh` | Same |
| geo | `curves/curve_to_mesh_simple_caps` | Same |
| geo | `curves/curve_to_points_spiral` | Same |
| geo | `curves/curve_topology` | Same |
| geo | `curves/curve_trim` | Same |
| geo | `curves/deform_curves_on_surface` | Same |
| geo | `curves/fillet_three_point` | Same |
| geo | `curves/handle_type_selection` | Same |
| geo | `curves/interpolate_curves/group_mismatch` | Same |
| geo | `curves/interpolate_curves/same_root_position` | Same |
| geo | `curves/interpolate_curves/single_group_no_up` | Same |
| geo | `curves/interpolate_curves/single_group_with_surface` | Same |
| geo | `curves/knot_structure` | Same |
| geo | `curves/many_nurbs_curves` | Same |
| geo | `curves/mesh_to_curve` | Same |
| geo | `curves/normals_free_normal_input` | Same |
| geo | `curves/normals_free_nurbs` | Same |
| geo | `curves/nurbs_to_bezier` | Same |
| geo | `curves/primitive_arc` | Same |
| geo | `curves/primitive_circle` | Same |
| geo | `curves/primitive_quadrilateral` | Same |
| geo | `curves/resolution_add` | Same |
| geo | `curves/resolution_default` | Same |
| geo | `curves/reverse_bezier_curves` | Same |
| geo | `curves/sample_curves` | Same |
| geo | `curves/set_curve_handles` | Same |
| geo | `curves/set_handle_type` | Same |
| geo | `curves/spline_parameter` | Same |
| geo | `curves/string_to_curves_overflow` | Same |
| geo | `curves/string_to_curves_pivot_point` | Same |
| geo | `curves/tangent_normal` | Same |
| geo | `curves/tangents_robust` | Same |
| geo | `curves/trim_single_point_last` | Same |
| geo | `foreach_geometry_element_zone/attribute_processing` | Same |
| geo | `foreach_geometry_element_zone/empty_zones` | Same |
| geo | `foreach_geometry_element_zone/iteration_domains` | Same |
| geo | `foreach_geometry_element_zone/mixed_outputs` | Same |
| geo | `foreach_geometry_element_zone/selection` | Same |
| geo | `foreach_geometry_element_zone/simple_plexus` | Same |
| geo | `foreach_geometry_element_zone/stars` | Same |
| geo | `geometry/array_rotation` | Same |
| geo | `geometry/bounding_box_suzanne` | Same |
| geo | `geometry/delete_geometry_propogate_corner_attribute` | Same |
| geo | `geometry/domain_size` | Same |
| geo | `geometry/duplicate_elements_curve_points` | Same |
| geo | `geometry/duplicate_elements_curve_splines` | Same |
| geo | `geometry/duplicate_elements_mesh_edges` | Same |
| geo | `geometry/duplicate_elements_mesh_faces` | Same |
| geo | `geometry/duplicate_elements_mesh_points` | Same |
| geo | `geometry/duplicate_elements_pointcloud_points` | Same |
| geo | `geometry/join_geometry_suzanne_cube` | Same |
| geo | `geometry/realize_instances_materials` | Same |
| geo | `geometry/realize_instances_two_curves` | Same |
| geo | `geometry/set_id` | Same |
| geo | `geometry/sort_elements` | Same |
| geo | `geometry/split_geometry` | Same |
| geo | `import/import_csv_dash_separated` | Same |
| geo | `import/import_csv_int_and_float` | Same |
| geo | `import/import_csv_random_floats` | Same |
| geo | `import/import_csv_simple` | Same |
| geo | `import/import_ply` | Same |
| geo | `import/import_stl` | Same |
| geo | `instance/instance_on_points` | Same |
| geo | `instance/instance_on_points_in_instances` | Same |
| geo | `instance/instance_to_points` | Same |
| geo | `instance/instance_transforms` | Same |
| geo | `instance/realize_instances_selection` | Same |
| geo | `list/basic_eval` | Same |
| geo | `list/get_item_dynamic` | Same |
| geo | `list/sort_reverse_list` | Same |
| geo | `list/to_single_value` | Same |
| geo | `mesh/bevel/BentL_test` | Same |
| geo | `mesh/bevel/Bent_test` | Same |
| geo | `mesh/bevel/Bentlines_test_1` | Same |
| geo | `mesh/bevel/Blocksteps_test_1` | Same |
| geo | `mesh/bevel/Blocksteps_test_2` | Same |
| geo | `mesh/bevel/Blocksteps_test_3` | Same |
| geo | `mesh/bevel/Blocksteps_test_7` | Same |
| geo | `mesh/bevel/Blocksteps_test_8` | Same |
| geo | `mesh/bevel/Bumptop` | Same |
| geo | `mesh/bevel/Cube_test_1` | Same |
| geo | `mesh/bevel/Cube_test_10` | Same |
| geo | `mesh/bevel/Cube_test_11` | Same |
| geo | `mesh/bevel/Cube_test_12` | Same |
| geo | `mesh/bevel/Cube_test_13` | Same |
| geo | `mesh/bevel/Cube_test_4` | Same |
| geo | `mesh/bevel/Cube_test_5` | Same |
| geo | `mesh/bevel/Cube_test_6` | Same |
| geo | `mesh/bevel/Cube_test_7` | Same |
| geo | `mesh/bevel/Cube_test_8` | Same |
| geo | `mesh/bevel/Cube_test_9` | Same |
| geo | `mesh/bevel/Flaretop_test_1` | Same |
| geo | `mesh/bevel/Flaretop_test_2` | Same |
| geo | `mesh/bevel/Multisegment_test_1` | Same |
| geo | `mesh/bevel/Pyramid4_test_1` | Same |
| geo | `mesh/bevel/Pyramid4_test_2` | Same |
| geo | `mesh/bevel/Pyramid4_test_3` | Same |
| geo | `mesh/bevel/Pyramid4_test_4` | Same |
| geo | `mesh/bevel/Pyramid4_test_5` | Same |
| geo | `mesh/bevel/Pyramid4_test_6` | Same |
| geo | `mesh/bevel/Pyramid4_test_7` | Same |
| geo | `mesh/bevel/Pyramid4_test_8` | Same |
| geo | `mesh/bevel/Pyramid4_test_9` | Same |
| geo | `mesh/bevel/Pyramid6_test_1` | Same |
| geo | `mesh/bevel/Pyramid6_test_2` | Same |
| geo | `mesh/bevel/Pyramid6_test_3` | Same |
| geo | `mesh/bevel/Saddle_test_1` | Same |
| geo | `mesh/bevel/Saddle_test_2` | Same |
| geo | `mesh/bevel/Sept_test_1` | Same |
| geo | `mesh/bevel/Spike_test` | Same |
| geo | `mesh/bevel/Tray` | Same |
| geo | `mesh/bevel/Window_test` | Same |
| geo | `mesh/bevel/Wires_test_1` | Same |
| geo | `mesh/bevel/Wires_test_2` | Same |
| geo | `mesh/bevel/cube3_test_1` | Same |
| geo | `mesh/bevel/cube3_test_2` | Same |
| geo | `mesh/bevel/cube3_test_3` | Same |
| geo | `mesh/bevel/cube3_test_4` | Same |
| geo | `mesh/bevel/cube3_test_5` | Same |
| geo | `mesh/bevel/cube3_test_6` | Same |
| geo | `mesh/bevel/tri1gap_test_1` | Same |
| geo | `mesh/bevel/tri1gap_test_10` | Same |
| geo | `mesh/bevel/tri1gap_test_2` | Same |
| geo | `mesh/bevel/tri1gap_test_3` | Same |
| geo | `mesh/bevel/tri1gap_test_4` | Same |
| geo | `mesh/bevel/tri1gap_test_5` | Same |
| geo | `mesh/bevel/tri1gap_test_6` | Same |
| geo | `mesh/bevel/tri1gap_test_7` | Same |
| geo | `mesh/bevel/tri1gap_test_8` | Same |
| geo | `mesh/bevel/tri1gap_test_9` | Same |
| geo | `mesh/bevel/tri2gaps_test_1` | Same |
| geo | `mesh/bevel/tri2gaps_test_2` | Same |
| geo | `mesh/bevel/tri2gaps_test_3` | Same |
| geo | `mesh/bevel/tri2gaps_test_4` | Same |
| geo | `mesh/bevel/tri2gaps_test_5` | Same |
| geo | `mesh/bevel/tri2gaps_test_6` | Same |
| geo | `mesh/bevel/tri3gaps_test_1` | Same |
| geo | `mesh/bevel/tri3gaps_test_2` | Same |
| geo | `mesh/bevel/tri3gaps_test_3` | Same |
| geo | `mesh/bevel/tri_test_1` | Same |
| geo | `mesh/bevel/tri_test_2` | Same |
| geo | `mesh/bevel/tri_test_3` | Same |
| geo | `mesh/bevel/tri_test_4` | Same |
| geo | `mesh/bevel/tri_test_5` | Same |
| geo | `mesh/bevel/tri_test_6` | Same |
| geo | `mesh/bevel/tri_test_7` | Same |
| geo | `mesh/bevel/tri_test_8` | Same |
| geo | `mesh/bevel/tri_test_9` | Same |
| geo | `mesh/dual_mesh_2poly_verts` | Same |
| geo | `mesh/dual_mesh_flipped_normals` | Same |
| geo | `mesh/dual_mesh_non_manifold_edge` | Same |
| geo | `mesh/dual_mesh_non_manifold_vert` | Same |
| geo | `mesh/dual_mesh_propagate_attributes` | Same |
| geo | `mesh/dual_mesh_suzanne` | Same |
| geo | `mesh/edge_angle` | Same |
| geo | `mesh/edge_angle_signed_big_face` | Same |
| geo | `mesh/edge_neighbors` | Same |
| geo | `mesh/edge_split` | Same |
| geo | `mesh/edge_vertices` | Same |
| geo | `mesh/extrude/complex_extrude_and_scale` | Same |
| geo | `mesh/extrude/edge_corner_selection_propagation` | Same |
| geo | `mesh/extrude/edge_distribute_propagation` | Same |
| geo | `mesh/extrude/edge_face_orientation_1` | Same |
| geo | `mesh/extrude/edge_face_propagation` | Same |
| geo | `mesh/extrude/edge_from_loose_edges_1` | Same |
| geo | `mesh/extrude/edge_from_loose_edges_2` | Same |
| geo | `mesh/extrude/face_extrude_and_scale` | Same |
| geo | `mesh/extrude/face_individual_selection_propagation_1` | Same |
| geo | `mesh/extrude/face_individual_selection_propagation_2` | Same |
| geo | `mesh/extrude/face_individual_selection_propagation_3` | Same |
| geo | `mesh/extrude/face_not_even_set_material` | Same |
| geo | `mesh/extrude/face_selection_propagation_1` | Same |
| geo | `mesh/extrude/face_selection_propagation_2` | Same |
| geo | `mesh/extrude/face_selection_propagation_3` | Same |
| geo | `mesh/extrude/faces_corner_interpolation` | Same |
| geo | `mesh/extrude/flip_faces` | Same |
| geo | `mesh/extrude/individual_shade_smooth_propagate` | Same |
| geo | `mesh/extrude/indivudual_corner_color_propagate` | Same |
| geo | `mesh/extrude/loose_edge_vert_extrude` | Same |
| geo | `mesh/extrude/plane_face_region` | Same |
| geo | `mesh/extrude/region_third_edge_type` | Same |
| geo | `mesh/extrude/sphere_set_material` | Same |
| geo | `mesh/face_area` | Same |
| geo | `mesh/face_is_planar` | Same |
| geo | `mesh/face_neighbors` | Same |
| geo | `mesh/flip_faces` | Same |
| geo | `mesh/mesh_island_random_color` | Same |
| geo | `mesh/mesh_topology` | Same |
| geo | `mesh/offset_corner_in_face_invalid_inputs` | Same |
| geo | `mesh/shortest_path` | Same |
| geo | `mesh/split_edges/cube` | Same |
| geo | `mesh/split_edges/deduplication` | Same |
| geo | `mesh/split_edges/edge_fan` | Same |
| geo | `mesh/split_edges/loose_edges` | Same |
| geo | `mesh/split_edges/ngons` | Same |
| geo | `mesh/split_edges/triangles` | Same |
| geo | `mesh/split_edges/ugly_cube` | Same |
| geo | `mesh/split_edges/vertex_groups` | Same |
| geo | `mesh/subdivision/color_attribute` | Same |
| geo | `mesh/subdivision/crease_duplicated` | Same |
| geo | `mesh/subdivision/loose_verts_edges` | Same |
| geo | `mesh/subdivision/subdivide` | Same |
| geo | `mesh/subdivision/subdivision_surface` | Same |
| geo | `mesh/subdivision/vertex_groups` | Same |
| geo | `mesh/triangulate` | Same |
| geo | `mesh/triangulate/mixed` | Same |
| geo | `mesh/triangulate/more_deduplication` | Same |
| geo | `mesh/triangulate/ngons` | Same |
| geo | `mesh/triangulate/quads_modes` | Same |
| geo | `mesh/triangulate/quads_selection` | Same |
| geo | `mesh/triangulate/triangle_deduplication` | Same |
| geo | `mesh/triangulate_deduplication` | Same |
| geo | `mesh/vertex_neighbors` | Same |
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
| geo | `points/point_distribute` | Same |
| geo | `points/point_instance` | Same |
| geo | `points/points_to_curves` | Same |
| geo | `repeat_zone/anonymous_attribute` | Same |
| geo | `repeat_zone/anonymous_attribute_border_link` | Same |
| geo | `repeat_zone/anonymous_attribute_border_link_output` | Same |
| geo | `repeat_zone/anonymous_attribute_empty_repeat` | Same |
| geo | `repeat_zone/anonymous_attribute_inside_created` | Same |
| geo | `repeat_zone/crash_T114442` | Same |
| geo | `repeat_zone/dangling_reroute_input` | Same |
| geo | `repeat_zone/fibonacci_sequence` | Same |
| geo | `simulation/index_of_nearest` | Same |
| geo | `simulation/rotating_cube` | Same |
| geo | `simulation/simple_attribute` | Same |
| geo | `simulation/simple_particles` | Same |
| geo | `simulation/two_simulations` | Same |
| geo | `simulation/value_only` | Same |
| geo | `texture/image_texture` | Same |
| geo | `texture/texture_gradient` | Same |
| geo | `texture/texture_gradient_diagonal` | Same |
| geo | `texture/texture_gradient_linear` | Same |
| geo | `texture/texture_gradient_quadratic` | Same |
| geo | `utilities/accumulate_field_column_grid` | Same |
| geo | `utilities/bundle_items` | Same |
| geo | `utilities/field_on_domain_demo` | Same |
| geo | `utilities/find_in_string` | Same |
| geo | `utilities/index_switch` | Same |
| geo | `utilities/join_bundle` | Same |
| geo | `utilities/math_add` | Same |
| geo | `utilities/math_matrix_svd` | Same |
| geo | `utilities/menu_switch_no_unnecessary_evaluation` | Same |
| geo | `utilities/menu_switch_selection` | Same |
| geo | `utilities/menu_switch_variations` | Same |
| geo | `utilities/muted_groups_different_input_subtype` | Same |
| geo | `utilities/nan_value` | Same |
| geo | `utilities/reverse_string` | Same |
| geo | `utilities/split_string` | Same |
| geo | `utilities/string_case` | Same |
| geo | `utilities/string_to_from_value` | Same |
| geo | `utilities/string_to_value_invalid` | Same |
| geo | `utilities/switch` | Same |
| geo | `utilities/trim_string` | Same |
| geo | `utilities/wrong_tree_type` | Same |
| geo | `vector/combine_xyz` | Same |
| geo | `vector/radial_tiling` | Same |
| geo | `vector/vector_map_range` | Same |
| geo | `vector/vector_map_range_plane` | Same |
| geo | `volume/volume_to_mesh` | Same |
| shader | `attributes/attribute_default_color` | Same (max_diff=0.00e+00) |
| shader | `displacement/both_displacement` | Same (max_diff=1.19e-08) |
| shader | `displacement/both_displacement_corner_normals` | Same (max_diff=1.19e-08) |
| shader | `displacement/both_displacement_image` | Same (max_diff=1.19e-08) |
| shader | `displacement/bump_glass` | Same (max_diff=4.77e-08) |
| shader | `displacement/bump_glossy` | Same (max_diff=1.19e-08) |
| shader | `displacement/bump_normal_texture` | Same (max_diff=9.54e-08) |
| shader | `displacement/bump_with_displacement` | Same (max_diff=1.19e-08) |
| shader | `displacement/compare_bump` | Same (max_diff=1.19e-08) |
| shader | `displacement/displacement_corner_normals` | Same (max_diff=2.74e-08) |
| shader | `displacement/displacement_flat_shading` | Same (max_diff=1.19e-08) |
| shader | `displacement/displacement_flat_smooth_shading` | Same (max_diff=1.92e-08) |
| shader | `displacement/true_displacement` | Same (max_diff=1.19e-08) |
| shader | `displacement/true_displacement_image` | Same (max_diff=1.19e-08) |
| shader | `displacement/true_displacement_scaled` | Same (max_diff=1.19e-08) |
| shader | `displacement/true_displacement_scaled_shared` | Same (max_diff=1.19e-08) |
| shader | `displacement/vector_displacement_object` | Same (max_diff=1.19e-08) |
| shader | `displacement/vector_displacement_tangent` | Same (max_diff=1.19e-08) |
| shader | `principled_bsdf/principled_bsdf_coat` | Same (max_diff=4.77e-08) |
| shader | `principled_bsdf/principled_bsdf_coat_zero_weight` | Same (max_diff=4.77e-08) |
| shader | `principled_bsdf/principled_bsdf_default` | Same (max_diff=4.77e-08) |
| shader | `principled_bsdf/principled_bsdf_emission` | Same (max_diff=4.77e-08) |
| shader | `principled_bsdf/principled_bsdf_emission_alpha` | Same (max_diff=4.77e-08) |
| shader | `principled_bsdf/principled_bsdf_metallic` | Same (max_diff=4.77e-08) |
| shader | `principled_bsdf/principled_bsdf_sheen` | Same (max_diff=4.77e-08) |
| shader | `principled_bsdf/principled_bsdf_specular` | Same (max_diff=2.38e-08) |
| shader | `principled_bsdf/principled_bsdf_subsurface` | Same (max_diff=4.77e-08) |
| shader | `principled_bsdf/principled_bsdf_thin_glass` | Same (max_diff=2.91e-08) |
| shader | `principled_bsdf/principled_bsdf_thin_subsurface` | Same (max_diff=7.81e-10) |
| shader | `principled_bsdf/principled_bsdf_thinfilm_metallic` | Same (max_diff=4.77e-08) |
| shader | `principled_bsdf/principled_bsdf_thinfilm_reflection` | Same (max_diff=4.77e-08) |
| shader | `principled_bsdf/principled_bsdf_transmission` | Same (max_diff=4.77e-08) |
| shader | `shader/bevel` | Same (max_diff=4.77e-08) |
| shader | `shader/bevel_mblur` | Same (max_diff=4.77e-08) |
| shader | `shader/blackbody` | Same (max_diff=3.76e-04) |
| shader | `shader/camera_data_distance` | Same (max_diff=1.19e-08) |
| shader | `shader/camera_data_vector` | Same (max_diff=2.94e-08) |
| shader | `shader/constant_fold` | Same (max_diff=9.54e-07) |
| shader | `shader/custom_normal_map` | Same (max_diff=1.19e-08) |
| shader | `shader/emission` | Same (max_diff=1.19e-08) |
| shader | `shader/float_math` | Same (max_diff=1.00e-07) |
| shader | `shader/fresnel_layer_weight` | Same (max_diff=1.21e-08) |
| shader | `shader/glossy_normal_map` | Same (max_diff=1.19e-08) |
| shader | `shader/holdout` | Same (max_diff=1.19e-08) |
| shader | `shader/hsv` | Same (max_diff=2.89e-06) |
| shader | `shader/input_boolean` | Same (max_diff=0.00e+00) |
| shader | `shader/input_integer` | Same (max_diff=0.00e+00) |
| shader | `shader/input_vector` | Same (max_diff=0.00e+00) |
| shader | `shader/input_vector_bsdf` | Same (max_diff=1.19e-08) |
| shader | `shader/invert` | Same (max_diff=8.37e-08) |
| shader | `shader/material_output_selection` | Same (max_diff=0.00e+00) |
| shader | `shader/menu` | Same (max_diff=2.98e-09) |
| shader | `shader/menu_switch` | Same (max_diff=2.98e-09) |
| shader | `shader/mix_color` | Same (max_diff=1.09e-03) |
| shader | `shader/node_group_color` | Same (max_diff=2.85e-08) |
| shader | `shader/node_group_float` | Same (max_diff=1.19e-08) |
| shader | `shader/node_group_vector` | Same (max_diff=1.19e-08) |
| shader | `shader/normal` | Same (max_diff=7.80e-08) |
| shader | `shader/normal_map_displaced` | Same (max_diff=1.19e-08) |
| shader | `shader/normal_map_transform` | Same (max_diff=2.61e-07) |
| shader | `shader/normal_mapping_light_leak` | Same (max_diff=4.77e-08) |
| shader | `shader/rgb_curves_input_0.5` | Same (max_diff=2.98e-09) |
| shader | `shader/rgb_curves_input_1.2` | Same (max_diff=2.98e-09) |
| shader | `shader/rgb_curves_input_2.0_extrapolate` | Same (max_diff=3.82e-09) |
| shader | `shader/rgb_curves_input_neg_0.5` | Same (max_diff=2.98e-09) |
| shader | `shader/rgb_curves_input_neg_1.2` | Same (max_diff=2.98e-09) |
| shader | `shader/rgb_curves_input_neg_2.0_extrapolate` | Same (max_diff=3.82e-09) |
| shader | `shader/scene_time` | Same (max_diff=9.16e-11) |
| shader | `shader/tex_voronoi` | Same (max_diff=2.88e-08) |
| shader | `shader/texture_coordinate_camera` | Same (max_diff=2.19e-08) |
| shader | `shader/texture_coordinate_generated` | Same (max_diff=1.81e-08) |
| shader | `shader/texture_coordinate_normal` | Same (max_diff=0.00e+00) |
| shader | `shader/texture_coordinate_object` | Same (max_diff=1.03e-08) |
| shader | `shader/texture_coordinate_object_with_reference` | Same (max_diff=6.74e-08) |
| shader | `shader/texture_coordinate_reflection` | Same (max_diff=1.19e-08) |
| shader | `shader/texture_coordinate_uv` | Same (max_diff=1.81e-08) |
| shader | `shader/texture_coordinate_window` | Same (max_diff=1.19e-08) |
| shader | `shader/vector_math` | Same (max_diff=4.77e-08) |
| shader | `shader/wavelength` | Same (max_diff=1.58e-04) |
| shader | `texture/brick` | Same (max_diff=8.65e-08) |
| shader | `texture/checker` | Same (max_diff=2.85e-08) |
| shader | `texture/garbor` | Same (max_diff=2.38e-07) |
| shader | `texture/gradient` | Same (max_diff=2.89e-08) |
| shader | `texture/image` | Same (max_diff=1.67e-06) |
| shader | `texture/magic` | Same (max_diff=8.09e-08) |
| shader | `texture/musgrave_fbm_36` | Same (max_diff=1.60e-07) |
| shader | `texture/musgrave_hetero_terrain_36` | Same (max_diff=2.75e-07) |
| shader | `texture/musgrave_hybrid_multifractal_36` | Same (max_diff=2.60e-08) |
| shader | `texture/musgrave_multifractal_36` | Same (max_diff=2.33e-07) |
| shader | `texture/musgrave_ridged_multifractal_36` | Same (max_diff=2.50e-08) |
| shader | `texture/noise` | Same (max_diff=2.91e-08) |
| shader | `texture/noise_lacunarity` | Same (max_diff=2.73e-08) |
| shader | `texture/voronoi_distace_to_edge` | Same (max_diff=1.29e-08) |
| shader | `texture/voronoi_distace_to_edge_fractal` | Same (max_diff=4.83e-09) |
| shader | `texture/voronoi_f1` | Same (max_diff=5.90e-08) |
| shader | `texture/voronoi_f1_fractal` | Same (max_diff=2.60e-07) |
| shader | `texture/voronoi_f2` | Same (max_diff=6.44e-08) |
| shader | `texture/voronoi_f2_fractal` | Same (max_diff=4.18e-07) |
| shader | `texture/voronoi_n_sphere_radius` | Same (max_diff=3.01e-08) |
| shader | `texture/voronoi_smooth_f1` | Same (max_diff=7.95e-08) |
| shader | `texture/voronoi_smooth_f1_fractal` | Same (max_diff=3.38e-07) |
| shader | `texture/wave_bands_saw` | Same (max_diff=4.90e-07) |
| shader | `texture/wave_bands_sine` | Same (max_diff=8.64e-07) |
| shader | `texture/wave_bands_triangle` | Same (max_diff=9.50e-07) |
| shader | `texture/wave_rings_saw` | Same (max_diff=9.54e-07) |
| shader | `texture/wave_rings_sine` | Same (max_diff=9.54e-07) |
| shader | `texture/wave_rings_triangle` | Same (max_diff=1.91e-06) |
| shader | `texture/white_noise_1spp` | Same (max_diff=2.47e-08) |
| shader | `texture/white_noise_256spp` | Same (max_diff=2.71e-08) |

## 7. GPU Render Parity (Bevy vs EEVEE, 78/109 within mean ΔE₀₀ ≤ 3.0 and p95 ≤ 10.0)

Each evaluated shader fixture's first material, rendered on a UV sphere and plane under one sun with no shadows or world light, by the generated plugin in headless Bevy and by Blender EEVEE. CIEDE2000 over pixels both renders cover, silhouettes excluded. Report only: not part of the ratchet. Method and error sources: `tools/render-parity/README.md`.

| Test ID | Channel status | Mean ΔE₀₀ | p95 ΔE₀₀ | Max ΔE₀₀ | Coverage mismatch |
| --- | --- | ---: | ---: | ---: | ---: |
| `shader/material_output_selection` ⚠️ | PASS | 83.19 | 83.19 | 83.19 | 0.0% |
| `shader/normal_map_displaced` ⚠️ | PASS | 9.07 | 36.33 | 86.75 | 0.0% |
| `principled_bsdf/principled_bsdf_emission_alpha` ⚠️ | PASS | 8.53 | 32.28 | 55.29 | 77.5% |
| `displacement/both_displacement_corner_normals` ⚠️ | PASS | 7.34 | 31.94 | 75.95 | 0.1% |
| `displacement/vector_displacement_object` ⚠️ | PASS | 6.86 | 27.95 | 78.62 | 0.0% |
| `displacement/both_displacement_image` ⚠️ | PASS | 6.83 | 26.87 | 74.76 | 2.7% |
| `displacement/vector_displacement_tangent` ⚠️ | PASS | 5.23 | 24.81 | 83.37 | 0.0% |
| `texture/musgrave_fbm_36` ⚠️ | PASS | 6.07 | 24.52 | 82.81 | 0.0% |
| `displacement/both_displacement` ⚠️ | PASS | 7.28 | 23.19 | 68.24 | 0.0% |
| `principled_bsdf/principled_bsdf_metallic` ⚠️ | PASS | 4.72 | 22.41 | 50.09 | 0.0% |
| `displacement/bump_glossy` ⚠️ | PASS | 13.88 | 22.25 | 60.45 | 0.0% |
| `displacement/bump_with_displacement` ⚠️ | PASS | 5.67 | 21.17 | 81.65 | 0.0% |
| `displacement/true_displacement_image` ⚠️ | PASS | 4.58 | 20.59 | 72.71 | 1.4% |
| `texture/noise_lacunarity` ⚠️ | PASS | 6.65 | 20.30 | 61.63 | 0.0% |
| `texture/voronoi_f1` ⚠️ | PASS | 4.03 | 20.08 | 83.56 | 0.0% |
| `displacement/compare_bump` ⚠️ | PASS | 4.38 | 16.65 | 77.38 | 0.0% |
| `shader/node_group_float` ⚠️ | PASS | 14.19 | 16.32 | 31.54 | 0.0% |
| `displacement/displacement_flat_shading` ⚠️ | PASS | 4.10 | 15.92 | 56.01 | 0.0% |
| `displacement/displacement_flat_smooth_shading` ⚠️ | PASS | 5.39 | 15.54 | 39.60 | 0.0% |
| `texture/voronoi_f2` ⚠️ | PASS | 2.38 | 14.18 | 63.70 | 0.0% |
| `texture/musgrave_hetero_terrain_36` ⚠️ | PASS | 3.18 | 13.36 | 100.00 | 0.0% |
| `texture/musgrave_multifractal_36` ⚠️ | PASS | 2.87 | 12.44 | 52.79 | 0.0% |
| `texture/voronoi_f2_fractal` ⚠️ | PASS | 3.23 | 12.14 | 48.43 | 0.0% |
| `principled_bsdf/principled_bsdf_emission` ⚠️ | PASS | 7.54 | 12.11 | 23.68 | 0.0% |
| `displacement/true_displacement` ⚠️ | PASS | 2.67 | 11.08 | 49.86 | 0.0% |
| `displacement/true_displacement_scaled` ⚠️ | PASS | 2.67 | 11.08 | 49.86 | 0.0% |
| `displacement/true_displacement_scaled_shared` ⚠️ | PASS | 2.67 | 11.08 | 49.86 | 0.0% |
| `texture/musgrave_ridged_multifractal_36` ⚠️ | PASS | 3.21 | 10.42 | 47.02 | 0.0% |
| `shader/glossy_normal_map` ⚠️ | PASS | 6.87 | 9.76 | 37.06 | 0.0% |
| `principled_bsdf/principled_bsdf_sheen` ⚠️ | PASS | 4.87 | 8.79 | 43.30 | 0.0% |
| `texture/voronoi_f1_fractal` | PASS | 2.38 | 7.85 | 36.42 | 0.0% |
| `texture/image` | PASS | 1.60 | 7.84 | 44.93 | 0.0% |
| `shader/tex_voronoi` | PASS | 0.99 | 6.92 | 53.78 | 0.0% |
| `texture/musgrave_hybrid_multifractal_36` | PASS | 1.04 | 6.74 | 51.36 | 0.0% |
| `principled_bsdf/principled_bsdf_coat_zero_weight` | PASS | 1.65 | 6.20 | 45.79 | 0.0% |
| `texture/brick` | PASS | 1.13 | 6.17 | 44.22 | 0.0% |
| `texture/wave_rings_saw` | PASS | 1.44 | 5.84 | 66.44 | 0.0% |
| `texture/wave_bands_saw` | PASS | 1.27 | 5.44 | 70.20 | 0.0% |
| `principled_bsdf/principled_bsdf_specular` | PASS | 1.92 | 4.52 | 40.42 | 0.0% |
| `principled_bsdf/principled_bsdf_coat` ⚠️ | PASS | 3.50 | 4.50 | 41.08 | 0.0% |
| `texture/voronoi_smooth_f1_fractal` | PASS | 1.59 | 4.49 | 32.46 | 0.0% |
| `shader/custom_normal_map` | PASS | 0.98 | 3.96 | 45.79 | 0.0% |
| `shader/wavelength` | PASS | 1.17 | 3.82 | 24.52 | 0.0% |
| `texture/noise` | PASS | 1.63 | 3.63 | 14.90 | 0.0% |
| `displacement/displacement_corner_normals` | PASS | 1.55 | 3.16 | 39.55 | 0.0% |
| `shader/normal_mapping_light_leak` | PASS | 1.23 | 2.88 | 14.53 | 0.0% |
| `shader/node_group_color` | PASS | 0.73 | 2.66 | 47.25 | 0.0% |
| `texture/wave_rings_sine` | PASS | 0.45 | 2.24 | 56.91 | 0.0% |
| `principled_bsdf/principled_bsdf_subsurface` | PASS | 1.32 | 2.22 | 41.54 | 0.0% |
| `texture/voronoi_distace_to_edge` | PASS | 0.43 | 2.22 | 28.59 | 0.0% |
| `shader/bevel` | PASS | 1.14 | 2.00 | 29.85 | 0.0% |
| `shader/bevel_mblur` | PASS | 1.14 | 2.00 | 29.85 | 0.0% |
| `texture/voronoi_distace_to_edge_fractal` | PASS | 0.68 | 1.99 | 19.74 | 0.0% |
| `shader/holdout` | PASS | 1.28 | 1.79 | 43.81 | 0.0% |
| `principled_bsdf/principled_bsdf_default` | PASS | 1.16 | 1.78 | 43.81 | 0.0% |
| `principled_bsdf/principled_bsdf_thinfilm_reflection` | PASS | 1.03 | 1.70 | 28.29 | 0.0% |
| `texture/wave_bands_sine` | PASS | 0.36 | 1.68 | 46.99 | 0.0% |
| `texture/checker` | PASS | 0.76 | 1.66 | 89.47 | 0.0% |
| `shader/vector_math` | PASS | 1.18 | 1.63 | 49.86 | 0.0% |
| `principled_bsdf/principled_bsdf_thin_glass` | PASS | 0.67 | 1.45 | 67.06 | 0.0% |
| `shader/blackbody` | PASS | 0.25 | 1.39 | 18.99 | 0.0% |
| `texture/voronoi_smooth_f1` | PASS | 0.30 | 1.23 | 40.46 | 0.0% |
| `displacement/bump_glass` | PASS | 0.71 | 1.11 | 3.23 | 0.0% |
| `shader/float_math` | PASS | 0.69 | 1.11 | 2.00 | 0.0% |
| `texture/wave_rings_triangle` | PASS | 0.35 | 1.11 | 41.69 | 0.0% |
| `shader/hsv` | PASS | 0.31 | 0.98 | 50.42 | 0.0% |
| `texture/wave_bands_triangle` | PASS | 0.27 | 0.98 | 38.22 | 0.0% |
| `texture/voronoi_n_sphere_radius` | PASS | 0.21 | 0.89 | 28.87 | 0.0% |
| `shader/normal_map_transform` | PASS | 0.27 | 0.88 | 38.57 | 0.0% |
| `principled_bsdf/principled_bsdf_thinfilm_metallic` | PASS | 0.54 | 0.82 | 5.84 | 0.0% |
| `shader/invert` | PASS | 0.27 | 0.76 | 45.09 | 0.0% |
| `principled_bsdf/principled_bsdf_transmission` | PASS | 0.43 | 0.63 | 1.47 | 0.0% |
| `texture/magic` | PASS | 0.21 | 0.63 | 42.67 | 0.0% |
| `displacement/bump_normal_texture` | PASS | 0.48 | 0.47 | 100.00 | 0.0% |
| `shader/texture_coordinate_reflection` | PASS | 0.47 | 0.47 | 100.00 | 0.0% |
| `shader/texture_coordinate_window` | PASS | 0.47 | 0.47 | 100.00 | 0.0% |
| `shader/camera_data_distance` | PASS | 0.04 | 0.42 | 8.94 | 0.0% |
| `texture/garbor` | PASS | 0.11 | 0.39 | 20.42 | 0.0% |
| `shader/texture_coordinate_camera` | PASS | 0.05 | 0.36 | 6.67 | 0.0% |
| `shader/texture_coordinate_object_with_reference` | PASS | 0.04 | 0.34 | 4.91 | 0.0% |
| `principled_bsdf/principled_bsdf_thin_subsurface` | PASS | 0.10 | 0.34 | 22.97 | 0.0% |
| `shader/mix_color` | PASS | 0.09 | 0.31 | 30.29 | 0.0% |
| `shader/texture_coordinate_uv` | PASS | 0.06 | 0.26 | 14.69 | 0.0% |
| `shader/fresnel_layer_weight` | PASS | 0.12 | 0.26 | 32.68 | 0.0% |
| `texture/gradient` | PASS | 0.03 | 0.24 | 14.05 | 0.0% |
| `shader/texture_coordinate_generated` | PASS | 0.07 | 0.22 | 24.38 | 0.0% |
| `shader/texture_coordinate_object` | PASS | 0.09 | 0.21 | 44.33 | 0.0% |
| `shader/texture_coordinate_normal` | PASS | 0.08 | 0.19 | 30.28 | 0.0% |
| `shader/camera_data_vector` | PASS | 0.01 | 0.13 | 0.39 | 0.0% |
| `attributes/attribute_default_color` | PASS | 0.00 | 0.00 | 0.00 | 0.0% |
| `shader/constant_fold` | PASS | 0.00 | 0.00 | 0.35 | 0.0% |
| `shader/emission` | PASS | 0.00 | 0.00 | 0.00 | 0.0% |
| `shader/input_boolean` | PASS | 0.00 | 0.00 | 0.00 | 0.0% |
| `shader/input_integer` | PASS | 0.00 | 0.00 | 0.00 | 0.0% |
| `shader/input_vector` | PASS | 0.00 | 0.00 | 0.00 | 0.0% |
| `shader/input_vector_bsdf` | PASS | 0.00 | 0.00 | 0.00 | 0.0% |
| `shader/menu` | PASS | 0.00 | 0.00 | 0.00 | 0.0% |
| `shader/menu_switch` | PASS | 0.00 | 0.00 | 0.00 | 0.0% |
| `shader/node_group_vector` | PASS | 0.00 | 0.00 | 0.00 | 0.0% |
| `shader/normal` | PASS | 0.00 | 0.00 | 0.35 | 0.0% |
| `shader/rgb_curves_input_0.5` | PASS | 0.00 | 0.00 | 0.00 | 0.0% |
| `shader/rgb_curves_input_1.2` | PASS | 0.00 | 0.00 | 0.00 | 0.0% |
| `shader/rgb_curves_input_2.0_extrapolate` | PASS | 0.00 | 0.00 | 0.00 | 0.0% |
| `shader/rgb_curves_input_neg_0.5` | PASS | 0.00 | 0.00 | 0.00 | 0.0% |
| `shader/rgb_curves_input_neg_1.2` | PASS | 0.00 | 0.00 | 0.00 | 0.0% |
| `shader/rgb_curves_input_neg_2.0_extrapolate` | PASS | 0.00 | 0.00 | 0.00 | 0.0% |
| `shader/scene_time` | PASS | 0.00 | 0.00 | 0.03 | 0.0% |
| `texture/white_noise_1spp` | PASS | 0.00 | 0.00 | 0.00 | 0.0% |
| `texture/white_noise_256spp` | PASS | 0.00 | 0.00 | 0.00 | 0.0% |
