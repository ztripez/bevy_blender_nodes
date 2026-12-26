# `bevy_blender_nodes_compiler`

Multi-stage dataflow compiler lowering Blender **Geometry Nodes**, **Shader Nodes**, and **F-Curve drivers** into standalone **Bevy `0.20.1`** Rust plugins and OpenPBR `1.1.2` WESL shaders.

## 4-Stage Execution Partitioning

`analyze_project` partitions every asset automatically by pure dataflow:

1. **`CompileTime`**: Pre-discretizes referenced splines, folds constant expressions, bakes static `ShaderNodeAmbientOcclusion` queries, and rasterizes parameter-free UV procedural noise/bump subgraphs into `256×256` RGBA8 textures and tangent-space normal maps.
2. **`CpuCreation`**: Compiles topology, curve, mesh, and stochastic PCG32 operations into native Rust.
3. **`Simulation` (`DynamicPose`)**: Compiles downstream instance selection, transforms, and F-Curve drivers.
4. **`GpuVertex` & `GpuFragment`**: Hoists eligible tail `SetPosition` deformations, shape-key morph targets, and `ShaderNodeDisplacement` (`base_height`) into `vertex.wesl`, and compiles `Principled BSDF` material graphs into OpenPBR `1.1.2` `fragment.wesl` targeting Bevy `0.20.1`'s native `PbrInput`.

## Regions

The stages say where an input takes effect. To evaluate no more than a change requires, the compiler also splits the geometry graph into regions, each made of the nodes that depend on the same inputs. A plugin gets one component and one kernel for every region. Only geometry crosses from one region to the next. Fields are compiled into each region that uses them. `eval_regions` evaluates a bundle in the same way with the interpreter.

## Quick Example

```rust
use bevy_blender_nodes_compiler::{analyze_project, eval_full_geometry, default_param_map};
use bevy_blender_nodes_ir::{GeoTreeIr, GraphNodeIr, NodeLinkIr, NodeSocketIr, ProjectIr, SocketValue};
use std::collections::BTreeMap;

let mut project = ProjectIr::new("ProceduralCube", "RootTree");
project.geo_trees.insert(
    "RootTree".to_string(),
    GeoTreeIr {
        name: "RootTree".to_string(),
        interface_inputs: Vec::new(),
        nodes: vec![
            GraphNodeIr {
                name: "Cube".to_string(),
                label: String::new(),
                bl_idname: "GeometryNodeMeshCube".to_string(),
                properties: BTreeMap::new(),
                inputs: vec![
                    NodeSocketIr {
                        identifier: "Size".to_string(),
                        name: "Size".to_string(),
                        bl_idname: "NodeSocketVector".to_string(),
                        default_value: Some(SocketValue::Vec3([1.0, 1.0, 1.0])),
                    },
                ],
                outputs: vec![NodeSocketIr {
                    identifier: "Mesh".to_string(),
                    name: "Mesh".to_string(),
                    bl_idname: "NodeSocketGeometry".to_string(),
                    default_value: None,
                }],
                color_ramp: None,
                curve_map: None,
                dynamic_items: Vec::new(),
                paired_output_node: None,
            },
            GraphNodeIr {
                name: "Group Output".to_string(),
                label: String::new(),
                bl_idname: "NodeGroupOutput".to_string(),
                properties: BTreeMap::new(),
                inputs: vec![NodeSocketIr {
                    identifier: "Geometry".to_string(),
                    name: "Geometry".to_string(),
                    bl_idname: "NodeSocketGeometry".to_string(),
                    default_value: None,
                }],
                outputs: Vec::new(),
                color_ramp: None,
                curve_map: None,
                dynamic_items: Vec::new(),
                paired_output_node: None,
            },
        ],
        links: vec![NodeLinkIr {
            from_node: "Cube".to_string(),
            from_socket: "Mesh".to_string(),
            from_socket_name: "Mesh".to_string(),
            to_node: "Group Output".to_string(),
            to_socket: "Geometry".to_string(),
            to_socket_name: "Geometry".to_string(),
            multi_input_sort_id: 0,
        }],
    },
);

let bundle = analyze_project(&project);
assert!(!bundle.report.has_errors());
let geo = eval_full_geometry(&bundle, &default_param_map(&project));
assert_eq!(geo.points.len(), 8);
assert_eq!(geo.points.face_count(), 6);
```
