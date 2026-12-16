# `bevy_blender_nodes_ir`

`bevy_blender_nodes_ir` defines the asset-agnostic intermediate representation (`.bbn.json`), safe Blender F-Curve driver AST ([`DriverExprIr`]), and binary mesh pack format (`BBNDPK02`) connecting Blender 5.x, MaterialX `1.39`, and `Substansiate` to `bevy_blender_nodes`.

## Example

```rust
use bevy_blender_nodes_ir::drivers::parse_driver_expr;
use std::collections::BTreeMap;

let expr = parse_driver_expr("max(0.003, 0.5 * hinge_open)")?;
let vars = BTreeMap::from([("hinge_open".to_string(), "Open".to_string())]);
let params = BTreeMap::from([("Open".to_string(), 0.8_f32)]);

assert!((expr.eval(&vars, &params) - 0.4).abs() < 1e-6);
# Ok::<(), bevy_blender_nodes_ir::drivers::DriverParseError>(())
```
