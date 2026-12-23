# Blender Upstream Parity Report

Automated parity scoreboard running upstream **Blender `v5.2.0`** test suites against `geo-bevy`.

> **Re-run:** `PYTHONDONTWRITEBYTECODE=1 python3 tools/check_blender_parity.py --blender-src /path/to/blender --cache-dir /path/to/cache --work-dir /path/to/work --flatpak`

## 1. Executive Summary

| Suite | Total | ✅ PASS | ⚠️ XFAIL_COMPARE (Parity Bug) | 🟡 XFAIL_UNSUPPORTED (Validate) | 🟠 XFAIL_UNSUPPORTED (Export) | ⚪ SKIP | Pass / Runnable |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Geometry Nodes** | 387 | **234** | 111 | 22 | 13 | 7 | **234/345 (67.8%)** |
| **Shader Nodes** | 134 | **101** | 8 | 17 | 0 | 8 | **101/109 (92.7%)** |

## 2. Geometry Nodes Breakdown by Blender Directory

| Category | Total | ✅ PASS | ⚠️ XFAIL_COMPARE | 🟡 Validate Unsup. | 🟠 Export Unsup. | ⚪ SKIP |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `155953-sim-cache-foreach-path` | 1 | 0 | 0 | 0 | 0 | 1 |
| `attributes` | 15 | 11 | 3 | 0 | 1 | 0 |
| `closure` | 11 | 6 | 5 | 0 | 0 | 0 |
| `curve_primitives` | 7 | 7 | 0 | 0 | 0 | 0 |
| `curves` | 38 | 22 | 12 | 3 | 1 | 0 |
| `curves/interpolate_curves` | 6 | 4 | 2 | 0 | 0 | 0 |
| `empty_object` | 1 | 0 | 0 | 0 | 1 | 0 |
| `essentials` | 2 | 0 | 1 | 1 | 0 | 0 |
| `foreach_geometry_element_zone` | 11 | 6 | 4 | 0 | 1 | 0 |
| `geometry` | 29 | 11 | 12 | 6 | 0 | 0 |
| `grease_pencil` | 2 | 0 | 0 | 0 | 2 | 0 |
| `import` | 7 | 6 | 1 | 0 | 0 | 0 |
| `instance` | 7 | 1 | 5 | 0 | 1 | 0 |
| `list` | 7 | 0 | 4 | 3 | 0 | 0 |
| `mesh` | 33 | 18 | 10 | 1 | 4 | 0 |
| `mesh/bevel` | 78 | 77 | 0 | 1 | 0 | 0 |
| `mesh/boolean` | 3 | 0 | 3 | 0 | 0 | 0 |
| `mesh/extrude` | 30 | 7 | 21 | 2 | 0 | 0 |
| `mesh/split_edges` | 9 | 8 | 1 | 0 | 0 | 0 |
| `mesh/subdivision` | 7 | 0 | 6 | 0 | 1 | 0 |
| `mesh/triangulate` | 6 | 1 | 5 | 0 | 0 | 0 |
| `mesh_primitives` | 12 | 12 | 0 | 0 | 0 | 0 |
| `physics_solver` | 6 | 0 | 0 | 0 | 0 | 6 |
| `points` | 3 | 1 | 2 | 0 | 0 | 0 |
| `repeat_zone` | 8 | 8 | 0 | 0 | 0 | 0 |
| `simulation` | 7 | 5 | 2 | 0 | 0 | 0 |
| `texture` | 5 | 5 | 0 | 0 | 0 | 0 |
| `utilities` | 23 | 16 | 2 | 4 | 1 | 0 |
| `vector` | 4 | 1 | 3 | 0 | 0 | 0 |
| `volume` | 9 | 1 | 7 | 1 | 0 | 0 |

## 3. Shader Nodes Breakdown by Blender Directory

| Category | Total | ✅ PASS | ⚠️ XFAIL_COMPARE | 🟡 Validate Unsup. | 🟠 Export Unsup. | ⚪ SKIP |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `attributes` | 5 | 1 | 0 | 4 | 0 | 0 |
| `displacement` | 21 | 17 | 0 | 4 | 0 | 0 |
| `principled_bsdf` | 15 | 14 | 0 | 1 | 0 | 0 |
| `shader` | 51 | 44 | 3 | 4 | 0 | 0 |
| `texture` | 42 | 25 | 5 | 4 | 0 | 8 |

## 4. Known Parity Divergences (`XFAIL_COMPARE`: 119)

Tests that export, validate, and evaluate cleanly in `geo-bevy`, but diverge from Blender's ground-truth oracle:

| Suite | Test ID | Blender Comparison / Divergence Detail |
| --- | --- | --- |
| geo | `attributes/bake_anonymous_attribute_reference` | Some values of the point attributes are different |
| geo | `attributes/modifier_write_to_position` | Some values of the point attributes are different |
| geo | `attributes/transfer_attribute` | Some values of the point attributes are different |
| geo | `closure/capture_anonymous_attribute` | Some values of the point attributes are different |
| geo | `closure/closure_to_list_anonymous_attributes` | Some values of the point attributes are different |
| geo | `closure/output_anonymous_attribute` | Some values of the point attributes are different |
| geo | `closure/passed_in_anonymous_attribute` | The number of points is different |
| geo | `closure/recursive_closure` | Some values of the point attributes are different |
| geo | `curves/curve_to_mesh_simple_caps` | The number of points is different |
| geo | `curves/curve_to_points` | Some values of the point attributes are different |
| geo | `curves/curve_trim` | Some attributes with the same name have different types |
| geo | `curves/fill_non_cyclic` | The geometries are the same up to a change of indices |
| geo | `curves/fillet_bezier_and_cyclic` | The number of points is different |
| geo | `curves/interpolate_curves/one_neighbor` | The sets of attribute ids are different |
| geo | `curves/interpolate_curves/separate_groups` | The number of points is different |
| geo | `curves/mesh_to_curve` | The sets of attribute ids are different |
| geo | `curves/normals_free_normal_input` | The number of points is different |
| geo | `curves/normals_free_nurbs` | The number of points is different |
| geo | `curves/reverse_bezier_curves` | The geometries are the same up to a change of indices |
| geo | `curves/set_handle_position_topology_change` | The sets of attribute ids are different |
| geo | `curves/spline_parameter` | Some values of the point attributes are different |
| geo | `curves/tangent_normal` | The number of points is different |
| geo | `essentials/array` | The number of points is different |
| geo | `foreach_geometry_element_zone/attribute_propagation` | The sets of attribute ids are different |
| geo | `foreach_geometry_element_zone/empty_zones` | Some values of the corner attributes are different |
| geo | `foreach_geometry_element_zone/multiple_components` | Some values of the point attributes are different |
| geo | `foreach_geometry_element_zone/propagate_in_zone` | Some values of the edge attributes are different |
| geo | `geometry/delete_geometry` | The number of points is different |
| geo | `geometry/delete_geometry_propogate_corner_attribute` | The number of corners is different |
| geo | `geometry/duplicate_elements_mesh_edges` | Some attributes with the same name have different types |
| geo | `geometry/duplicate_elements_mesh_faces` | Some values of the point attributes are different |
| geo | `geometry/duplicate_elements_pointcloud_points` | The number of points is different |
| geo | `geometry/merge_by_distance` | The number of points is different |
| geo | `geometry/merge_by_distance_distribute_points` | The number of points is different |
| geo | `geometry/merge_geometry` | The number of corners is different |
| geo | `geometry/merge_geometry_simple` | The number of points is different |
| geo | `geometry/raycast` | Some values of the point attributes are different |
| geo | `geometry/realize_instances_materials` | Some attributes with the same name have different types |
| geo | `geometry/set_grid_transform` | The number of points is different |
| geo | `import/import_obj` | The sets of attribute ids are different |
| geo | `instance/instance_on_points` | The number of points is different |
| geo | `instance/instance_on_points_in_instances` | The number of points is different |
| geo | `instance/instance_to_points` | The sets of attribute ids are different |
| geo | `instance/instance_transforms` | The sets of attribute ids are different |
| geo | `instance/realize_instances_depth` | The number of points is different |
| geo | `list/basic_eval` | Some values of the point attributes are different |
| geo | `list/get_item_dynamic` | Some values of the point attributes are different |
| geo | `list/sort_reverse_list` | The number of points is different |
| geo | `list/to_single_value` | Some values of the point attributes are different |
| geo | `mesh/boolean/boolean_diff` | Some values of the point attributes are different |
| geo | `mesh/boolean/boolean_intersect` | Some values of the point attributes are different |
| geo | `mesh/boolean/manifold_boolean_diff` | Some values of the face attributes are different |
| geo | `mesh/dual_mesh_propagate_attributes` | Some values of the point attributes are different |
| geo | `mesh/edge_angle` | Some values of the point attributes are different |
| geo | `mesh/extrude/complex_extrude_and_scale` | Some values of the face attributes are different |
| geo | `mesh/extrude/edge_corner_propagation` | The number of points is different |
| geo | `mesh/extrude/edge_edge_selection_propagation_1` | The sets of attribute ids are different |
| geo | `mesh/extrude/edge_edge_selection_propagation_2` | The sets of attribute ids are different |
| geo | `mesh/extrude/edge_face_orientation_1` | The number of points is different |
| geo | `mesh/extrude/face_extrude_and_scale` | Some values of the point attributes are different |
| geo | `mesh/extrude/face_individual_selection_propagation_1` | Some values of the corner attributes are different |
| geo | `mesh/extrude/face_individual_selection_propagation_2` | Some values of the corner attributes are different |
| geo | `mesh/extrude/face_individual_selection_propagation_3` | Some values of the corner attributes are different |
| geo | `mesh/extrude/face_not_even_set_material` | Some values of the face attributes are different |
| geo | `mesh/extrude/face_selection_propagation_1` | Some values of the corner attributes are different |
| geo | `mesh/extrude/face_selection_propagation_2` | Some values of the corner attributes are different |
| geo | `mesh/extrude/face_selection_propagation_3` | Some values of the corner attributes are different |
| geo | `mesh/extrude/faces_corner_interpolation` | Some values of the corner attributes are different |
| geo | `mesh/extrude/flip_faces` | The geometries are the same up to a change of indices |
| geo | `mesh/extrude/individual_shade_smooth_propagate` | Some values of the point attributes are different |
| geo | `mesh/extrude/indivudual_corner_color_propagate` | Some values of the point attributes are different |
| geo | `mesh/extrude/region_edge_propagation` | The sets of attribute ids are different |
| geo | `mesh/extrude/simple_random_grid` | Some attributes with the same name have different types |
| geo | `mesh/extrude/sphere_set_material` | Some values of the face attributes are different |
| geo | `mesh/extrude/vertex_extrude_and_propagate` | The sets of attribute ids are different |
| geo | `mesh/face_group_boundaries` | The number of points is different |
| geo | `mesh/flip_faces` | Some values of the corner attributes are different |
| geo | `mesh/material_selection` | The number of points is different |
| geo | `mesh/sample_nearest_mesh` | The number of points is different |
| geo | `mesh/sample_nearest_surface` | The number of points is different |
| geo | `mesh/sample_uv_surface` | The sets of attribute ids are different |
| geo | `mesh/split_edges/partial_selection` | The number of points is different |
| geo | `mesh/subdivision/color_attribute` | Some values of the corner attributes are different |
| geo | `mesh/subdivision/crease_duplicated` | Some values of the corner attributes are different |
| geo | `mesh/subdivision/loose_verts_edges` | Some values of the point attributes are different |
| geo | `mesh/subdivision/subdivide` | The geometries are the same up to a change of indices |
| geo | `mesh/subdivision/subdivision_surface` | Some values of the corner attributes are different |
| geo | `mesh/subdivision/vertex_groups` | Some values of the point attributes are different |
| geo | `mesh/triangulate/mixed` | The edge topology is different |
| geo | `mesh/triangulate/more_deduplication` | The edge topology is different |
| geo | `mesh/triangulate/ngons` | The edge topology is different |
| geo | `mesh/triangulate/quads_modes` | The edge topology is different |
| geo | `mesh/triangulate/quads_selection` | The edge topology is different |
| geo | `mesh/triangulate_deduplication` | The edge topology is different |
| geo | `mesh/uv_unwrap` | Some values of the corner attributes are different |
| geo | `points/point_distribute` | The number of points is different |
| geo | `points/point_instance` | Some attributes with the same name have different types |
| geo | `simulation/anonymous_attribute_through_border` | Some values of the point attributes are different |
| geo | `simulation/simple_particles` | The sets of attribute ids are different |
| geo | `utilities/invalid_trees` | The number of points is different |
| geo | `utilities/join_bundle` | The number of points is different |
| geo | `vector/radial_tiling` | The geometries are the same up to a change of indices |
| geo | `vector/vector_map_range` | The sets of attribute ids are different |
| geo | `vector/vector_map_range_plane` | Some values of the face attributes are different |
| geo | `volume/clip_grid` | The number of points is different |
| geo | `volume/cube_grid_topology` | The number of points is different |
| geo | `volume/grid_advect` | The number of points is different |
| geo | `volume/grid_dilate` | Some values of the point attributes are different |
| geo | `volume/grid_to_points` | The number of points is different |
| geo | `volume/mesh_to_volume` | The number of points is different |
| geo | `volume/sdf_grid_filtering` | The number of points is different |
| shader | `shader/mix_color` | Shader channel mismatch (max_diff=0.00109 at Divide[1].emission_color.G (got=4727.21300, cycles=4727.21191)) |
| shader | `shader/normal_map_transform` | Shader channel mismatch (max_diff=0.42456 at Material[1].emission_color.G (got=0.00000, cycles=0.42456)) |
| shader | `shader/texture_coordinate_object_with_reference` | Shader channel mismatch (max_diff=0.87017 at Object[2].emission_color.B (got=0.90909, cycles=0.03892)) |
| shader | `texture/image` | Shader channel mismatch (max_diff=0.23398 at Tube[3].emission_color.G (got=0.21404, cycles=0.44802)) |
| shader | `texture/noise` | Shader channel mismatch (max_diff=0.00204 at High Deatil, High Roughness, High Distortion Color[3].emission_color.R (got=0.55027, cycles=0.54823)) |
| shader | `texture/noise_lacunarity` | Shader channel mismatch (max_diff=0.01688 at High Deatil, High Roughness, High Distortion Color Normalize[0].emission_color.R (got=0.42376, cycles=0.44064)) |
| shader | `texture/voronoi_smooth_f1` | Shader channel mismatch (max_diff=0.01810 at Voronoi - 2D - Position[2].emission_color.B (got=-0.01810, cycles=0.00000)) |
| shader | `texture/voronoi_smooth_f1_fractal` | Shader channel mismatch (max_diff=0.00605 at Voronoi - 2D - Position[2].emission_color.B (got=-0.00605, cycles=0.00000)) |

## 5. Divergence clusters (45)

`XFAIL_COMPARE` failures grouped by root cause, largest first. Attribute-set clusters list the attributes Blender has that geo-bevy lacks (missing) and the reverse (extra); count clusters list the domains whose sizes differ.

| Suite | Kind | Cluster | Count | Fixtures |
| --- | --- | --- | ---: | --- |
| geo | value | POINT `position` | 20 | `attributes/modifier_write_to_position`, `closure/capture_anonymous_attribute`, `closure/output_anonymous_attribute`, `closure/recursive_closure`, `curves/fill_non_cyclic`, `curves/reverse_bezier_curves`, `geometry/duplicate_elements_mesh_faces`, `list/to_single_value`, `mesh/boolean/boolean_diff`, `mesh/boolean/boolean_intersect`, `mesh/extrude/face_extrude_and_scale`, `mesh/extrude/individual_shade_smooth_propagate`, `mesh/extrude/indivudual_corner_color_propagate`, `mesh/subdivision/loose_verts_edges`, `mesh/subdivision/subdivide`, `mesh/subdivision/vertex_groups`, `simulation/anonymous_attribute_through_border`, `vector/radial_tiling`, `vector/vector_map_range_plane`, `volume/grid_dilate` |
| geo | count | domain POINT, EDGE, FACE, CORNER | 15 | `curves/tangent_normal`, `geometry/merge_by_distance`, `geometry/merge_geometry_simple`, `geometry/set_grid_transform`, `mesh/extrude/edge_corner_propagation`, `mesh/extrude/edge_face_orientation_1`, `mesh/face_group_boundaries`, `utilities/invalid_trees`, `utilities/join_bundle`, `volume/clip_grid`, `volume/cube_grid_topology`, `volume/grid_advect`, `volume/grid_to_points`, `volume/mesh_to_volume`, `volume/sdf_grid_filtering` |
| shader | shader | channel mismatch | 8 | `shader/mix_color`, `shader/normal_map_transform`, `shader/texture_coordinate_object_with_reference`, `texture/image`, `texture/noise`, `texture/noise_lacunarity`, `texture/voronoi_smooth_f1`, `texture/voronoi_smooth_f1_fractal` |
| geo | value | CORNER `test` | 6 | `mesh/extrude/face_individual_selection_propagation_1`, `mesh/extrude/face_individual_selection_propagation_2`, `mesh/extrude/face_individual_selection_propagation_3`, `mesh/extrude/face_selection_propagation_1`, `mesh/extrude/face_selection_propagation_2`, `mesh/extrude/face_selection_propagation_3` |
| geo | attribute set | missing [sharp_edge] / extra [] | 5 | `curves/curve_to_mesh_simple_caps`, `mesh/extrude/edge_edge_selection_propagation_1`, `mesh/extrude/edge_edge_selection_propagation_2`, `mesh/extrude/region_edge_propagation`, `mesh/extrude/vertex_extrude_and_propagate` |
| geo | count | domain POINT, EDGE | 5 | `curves/fillet_bezier_and_cyclic`, `curves/normals_free_normal_input`, `curves/normals_free_nurbs`, `geometry/delete_geometry`, `mesh/split_edges/partial_selection` |
| geo | value | EDGE `.select_edge` | 5 | `mesh/extrude/faces_corner_interpolation`, `mesh/subdivision/color_attribute`, `mesh/subdivision/crease_duplicated`, `mesh/subdivision/subdivision_surface`, `mesh/triangulate/ngons` |
| geo | value | CORNER `UVMap` | 4 | `foreach_geometry_element_zone/empty_zones`, `mesh/flip_faces`, `mesh/triangulate/more_deduplication`, `mesh/triangulate_deduplication` |
| geo | value | FACE `material_index` | 4 | `mesh/boolean/manifold_boolean_diff`, `mesh/extrude/complex_extrude_and_scale`, `mesh/extrude/face_not_even_set_material`, `mesh/extrude/sphere_set_material` |
| geo | attribute set | missing [.select_poly, Col, UVMap, id] / extra [normal, rotation] | 3 | `mesh/sample_nearest_mesh`, `mesh/sample_nearest_surface`, `mesh/sample_uv_surface` |
| geo | attribute set | missing [UVMap] / extra [] | 3 | `instance/instance_on_points`, `instance/instance_on_points_in_instances`, `instance/instance_transforms` |
| geo | type | .select_edge (POINT:BOOLEAN vs EDGE:BOOLEAN) | 3 | `geometry/duplicate_elements_mesh_edges`, `mesh/extrude/simple_random_grid`, `points/point_instance` |
| geo | attribute set | missing [.select_poly, UVMap, id] / extra [normal, rotation] | 2 | `geometry/merge_by_distance_distribute_points`, `points/point_distribute` |
| geo | count | domain FACE, CORNER | 2 | `geometry/delete_geometry_propogate_corner_attribute`, `geometry/merge_geometry` |
| geo | other | The edge topology is different | 2 | `mesh/triangulate/mixed`, `mesh/triangulate/quads_selection` |
| geo | type | .select_edge (POINT:BOOLEAN vs EDGE:BOOLEAN), .select_poly (POINT:BOOLEAN vs FACE:BOOLEAN) | 2 | `curves/curve_trim`, `geometry/realize_instances_materials` |
| geo | value | POINT `test` | 2 | `list/basic_eval`, `list/get_item_dynamic` |
| geo | attribute set | missing [.sculpt_face_set, .sculpt_mask] / extra [radius] | 1 | `curves/mesh_to_curve` |
| geo | attribute set | missing [.select_edge, .select_poly, UVMap] / extra [] | 1 | `instance/instance_to_points` |
| geo | attribute set | missing [.select_poly, Group, UVMap, id, rest_position] / extra [normal, rotation] | 1 | `curves/interpolate_curves/separate_groups` |
| geo | attribute set | missing [.select_poly, UVMap, id, rest_position] / extra [normal, rotation] | 1 | `curves/interpolate_curves/one_neighbor` |
| geo | attribute set | missing [Group] / extra [] | 1 | `instance/realize_instances_depth` |
| geo | attribute set | missing [UVMap] / extra [.select_edge, .select_poly] | 1 | `simulation/simple_particles` |
| geo | attribute set | missing [] / extra [UVMap] | 1 | `curves/set_handle_position_topology_change` |
| geo | attribute set | missing [attr1] / extra [] | 1 | `foreach_geometry_element_zone/attribute_propagation` |
| geo | attribute set | missing [custom_normal, sharp_edge] / extra [] | 1 | `import/import_obj` |
| geo | attribute set | missing [id, instance_index, instance_random] / extra [] | 1 | `essentials/array` |
| geo | attribute set | missing [id, uv_map] / extra [normal, rotation] | 1 | `geometry/duplicate_elements_pointcloud_points` |
| geo | attribute set | missing [id] / extra [normal, rotation] | 1 | `mesh/material_selection` |
| geo | attribute set | missing [uv_map] / extra [] | 1 | `vector/vector_map_range` |
| geo | attribute set | missing [value] / extra [sharp_face] | 1 | `closure/passed_in_anonymous_attribute` |
| geo | count | domain POINT | 1 | `list/sort_reverse_list` |
| geo | other | The geometries are the same up to a change of indices | 1 | `mesh/extrude/flip_faces` |
| geo | value | CORNER `Angle` | 1 | `mesh/uv_unwrap` |
| geo | value | EDGE `top_edge` | 1 | `foreach_geometry_element_zone/propagate_in_zone` |
| geo | value | FACE `random_1` | 1 | `mesh/triangulate/quads_modes` |
| geo | value | POINT `A` | 1 | `closure/closure_to_list_anonymous_attributes` |
| geo | value | POINT `color` | 1 | `curves/curve_to_points` |
| geo | value | POINT `factor` | 1 | `curves/spline_parameter` |
| geo | value | POINT `hit_normal` | 1 | `geometry/raycast` |
| geo | value | POINT `id:random_value_override_wrong_domain` | 1 | `attributes/transfer_attribute` |
| geo | value | POINT `idx` | 1 | `foreach_geometry_element_zone/multiple_components` |
| geo | value | POINT `point` | 1 | `mesh/dual_mesh_propagate_attributes` |
| geo | value | POINT `signed_angle` | 1 | `mesh/edge_angle` |
| geo | value | POINT `value` | 1 | `attributes/bake_anonymous_attribute_reference` |

## 6. Passing Upstream Blender Tests (335)

| Suite | Test ID | Oracle Result |
| --- | --- | --- |
| geo | `attributes/attribute_clamp` | Same |
| geo | `attributes/attribute_curve_map` | Same |
| geo | `attributes/attribute_map_range` | Same |
| geo | `attributes/attribute_proximity` | Same |
| geo | `attributes/attribute_statistics` | Same |
| geo | `attributes/blur_attribute` | Same |
| geo | `attributes/capture_attribute_selection` | Same |
| geo | `attributes/remove_named_attribute` | Same |
| geo | `attributes/rename_attribute` | Same |
| geo | `attributes/single_value_with_selection` | Same |
| geo | `attributes/write_to_vertex_group_simple` | Same |
| geo | `closure/bad_closure_signature` | Same |
| geo | `closure/capture_group_inputs_directly` | Same |
| geo | `closure/closure_capture_geometry` | Same |
| geo | `closure/field_pass_through` | Same |
| geo | `closure/pass_through` | Same |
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
| geo | `curves/curve_to_points_spiral` | Same |
| geo | `curves/curve_topology` | Same |
| geo | `curves/deform_curves_on_surface` | Same |
| geo | `curves/fillet_three_point` | Same |
| geo | `curves/handle_type_selection` | Same |
| geo | `curves/interpolate_curves/group_mismatch` | Same |
| geo | `curves/interpolate_curves/same_root_position` | Same |
| geo | `curves/interpolate_curves/single_group_no_up` | Same |
| geo | `curves/interpolate_curves/single_group_with_surface` | Same |
| geo | `curves/knot_structure` | Same |
| geo | `curves/many_nurbs_curves` | Same |
| geo | `curves/nurbs_to_bezier` | Same |
| geo | `curves/primitive_arc` | Same |
| geo | `curves/primitive_circle` | Same |
| geo | `curves/primitive_quadrilateral` | Same |
| geo | `curves/resolution_add` | Same |
| geo | `curves/resolution_default` | Same |
| geo | `curves/sample_curves` | Same |
| geo | `curves/set_curve_handles` | Same |
| geo | `curves/set_handle_type` | Same |
| geo | `curves/tangents_robust` | Same |
| geo | `curves/trim_single_point_last` | Same |
| geo | `foreach_geometry_element_zone/attribute_processing` | Same |
| geo | `foreach_geometry_element_zone/iteration_domains` | Same |
| geo | `foreach_geometry_element_zone/mixed_outputs` | Same |
| geo | `foreach_geometry_element_zone/selection` | Same |
| geo | `foreach_geometry_element_zone/simple_plexus` | Same |
| geo | `foreach_geometry_element_zone/stars` | Same |
| geo | `geometry/array_rotation` | Same |
| geo | `geometry/bounding_box_suzanne` | Same |
| geo | `geometry/domain_size` | Same |
| geo | `geometry/duplicate_elements_curve_points` | Same |
| geo | `geometry/duplicate_elements_curve_splines` | Same |
| geo | `geometry/duplicate_elements_mesh_points` | Same |
| geo | `geometry/join_geometry_suzanne_cube` | Same |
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
| geo | `instance/realize_instances_selection` | Same |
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
| geo | `mesh/dual_mesh_suzanne` | Same |
| geo | `mesh/edge_angle_signed_big_face` | Same |
| geo | `mesh/edge_neighbors` | Same |
| geo | `mesh/edge_split` | Same |
| geo | `mesh/edge_vertices` | Same |
| geo | `mesh/extrude/edge_corner_selection_propagation` | Same |
| geo | `mesh/extrude/edge_face_propagation` | Same |
| geo | `mesh/extrude/edge_from_loose_edges_1` | Same |
| geo | `mesh/extrude/edge_from_loose_edges_2` | Same |
| geo | `mesh/extrude/loose_edge_vert_extrude` | Same |
| geo | `mesh/extrude/plane_face_region` | Same |
| geo | `mesh/extrude/region_third_edge_type` | Same |
| geo | `mesh/face_area` | Same |
| geo | `mesh/face_is_planar` | Same |
| geo | `mesh/face_neighbors` | Same |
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
| geo | `mesh/triangulate` | Same |
| geo | `mesh/triangulate/triangle_deduplication` | Same |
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
| geo | `utilities/math_add` | Same |
| geo | `utilities/math_matrix_svd` | Same |
| geo | `utilities/menu_switch_no_unnecessary_evaluation` | Same |
| geo | `utilities/menu_switch_variations` | Same |
| geo | `utilities/muted_groups_different_input_subtype` | Same |
| geo | `utilities/nan_value` | Same |
| geo | `utilities/reverse_string` | Same |
| geo | `utilities/string_to_value_invalid` | Same |
| geo | `utilities/switch` | Same |
| geo | `utilities/trim_string` | Same |
| geo | `utilities/wrong_tree_type` | Same |
| geo | `vector/combine_xyz` | Same |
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
| shader | `shader/hsv` | Same (max_diff=1.14e-05) |
| shader | `shader/input_boolean` | Same (max_diff=0.00e+00) |
| shader | `shader/input_integer` | Same (max_diff=0.00e+00) |
| shader | `shader/input_vector` | Same (max_diff=0.00e+00) |
| shader | `shader/input_vector_bsdf` | Same (max_diff=1.19e-08) |
| shader | `shader/invert` | Same (max_diff=8.37e-08) |
| shader | `shader/material_output_selection` | Same (max_diff=0.00e+00) |
| shader | `shader/menu` | Same (max_diff=2.98e-09) |
| shader | `shader/menu_switch` | Same (max_diff=2.98e-09) |
| shader | `shader/node_group_color` | Same (max_diff=2.85e-08) |
| shader | `shader/node_group_float` | Same (max_diff=1.19e-08) |
| shader | `shader/node_group_vector` | Same (max_diff=1.19e-08) |
| shader | `shader/normal` | Same (max_diff=7.80e-08) |
| shader | `shader/normal_map_displaced` | Same (max_diff=1.19e-08) |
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
| shader | `shader/texture_coordinate_reflection` | Same (max_diff=1.19e-08) |
| shader | `shader/texture_coordinate_uv` | Same (max_diff=1.81e-08) |
| shader | `shader/texture_coordinate_window` | Same (max_diff=1.19e-08) |
| shader | `shader/vector_math` | Same (max_diff=4.77e-08) |
| shader | `shader/wavelength` | Same (max_diff=1.58e-04) |
| shader | `texture/brick` | Same (max_diff=8.65e-08) |
| shader | `texture/checker` | Same (max_diff=2.85e-08) |
| shader | `texture/garbor` | Same (max_diff=2.38e-07) |
| shader | `texture/gradient` | Same (max_diff=2.89e-08) |
| shader | `texture/magic` | Same (max_diff=8.09e-08) |
| shader | `texture/musgrave_fbm_36` | Same (max_diff=3.70e-06) |
| shader | `texture/musgrave_hetero_terrain_36` | Same (max_diff=4.46e-07) |
| shader | `texture/musgrave_hybrid_multifractal_36` | Same (max_diff=6.82e-07) |
| shader | `texture/musgrave_multifractal_36` | Same (max_diff=4.06e-06) |
| shader | `texture/musgrave_ridged_multifractal_36` | Same (max_diff=1.10e-06) |
| shader | `texture/voronoi_distace_to_edge` | Same (max_diff=1.29e-08) |
| shader | `texture/voronoi_distace_to_edge_fractal` | Same (max_diff=4.83e-09) |
| shader | `texture/voronoi_f1` | Same (max_diff=5.90e-08) |
| shader | `texture/voronoi_f1_fractal` | Same (max_diff=2.60e-07) |
| shader | `texture/voronoi_f2` | Same (max_diff=6.44e-08) |
| shader | `texture/voronoi_f2_fractal` | Same (max_diff=4.18e-07) |
| shader | `texture/voronoi_n_sphere_radius` | Same (max_diff=3.01e-08) |
| shader | `texture/wave_bands_saw` | Same (max_diff=4.90e-07) |
| shader | `texture/wave_bands_sine` | Same (max_diff=8.64e-07) |
| shader | `texture/wave_bands_triangle` | Same (max_diff=9.50e-07) |
| shader | `texture/wave_rings_saw` | Same (max_diff=9.54e-07) |
| shader | `texture/wave_rings_sine` | Same (max_diff=9.54e-07) |
| shader | `texture/wave_rings_triangle` | Same (max_diff=1.91e-06) |
| shader | `texture/white_noise_1spp` | Same (max_diff=2.47e-08) |
| shader | `texture/white_noise_256spp` | Same (max_diff=2.71e-08) |
