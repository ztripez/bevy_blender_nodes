---
name: blender-parity-proof
description: Prove that a change to node behaviour, attributes, instances or generated code in bevy_blender_nodes matches Blender and does not change other assets. Use when fixing a wrong result, adding a node or mode, changing the geometry kernel or the interpreter, optimizing a rebuild, or deciding whether existing plugins must be regenerated. Not for shader renders or for making a release.
compatibility: Needs Blender 5.2 or newer on the command line and the Rust toolchain of the workspace
---

# Prove a behaviour change against Blender

Blender's result decides what is right, not a reading of its source. Read the source to choose the cases, then let Blender answer them.

Keep every output (build folder, recordings, logs) outside the repository.

## 1. Record what Blender does

Write a cases file and record it. Three sets are kept as regression tests and show the form. All of their cases must match:

- [references/join_cases.py](references/join_cases.py): joins, realized instances and repeated stores.
- [references/material_cases.py](references/material_cases.py): material slots and material indices.
- [references/radius_cases.py](references/radius_cases.py): curve and point radius, tilt, and built-in attributes that are stored, removed or read by name.

```sh
blender -b --factory-startup --python-exit-code 3 \
  --python .agents/skills/blender-parity-proof/scripts/record_cases.py -- CASES.py $OUT/recorded
python3 .agents/skills/blender-parity-proof/scripts/compare_cases.py $CLI $OUT/recorded $OUT/ours
```

Choose cases that can fail:

- Cross the inputs in both orders. A join that keeps the first input's type passes when the richer type happens to come first. Python links to a multi-input socket end up in reverse order.
- Give every element another value, and the inputs different sizes. Constant fields hide a wrong element order.
- Include one input alone, an input that lacks the attribute, and nested instances. Blender copies a mesh that is alone in the result and skips the general rule.
- Cover mesh, point cloud and curves. They follow different rules; for example, realized curves take instance attributes on the spline domain, and the curves inside instances come before the ones beside them.
- Read built-in attributes three ways: with their field input, with Named Attribute, and with its Exists output. Blender's curve primitives have no `radius`, and Blender's own upgrade of old files depends on Exists.
- Store with a selection that leaves elements out. What they keep is a rule of its own for built-in attributes.
- Avoid primitives with a known different element order, such as Mesh Cube edges. Use grids.

Run the comparison with the CLI from before the change too. It must report the cases you meant to fix.

Parity targets Blender 5.2. Record with 5.2 when a newer version gives another result.

## 2. Write the tests before the fix

- Core behaviour: an integration test in `crates/bevy_blender_nodes_core/tests/`, with values taken from `ref.json`.
- Anything a graph can reach: a case in `tools/codegen-behaviour/src/cases/`. `both(name)` in its test checks that the interpreter and the generated plugin agree.

## 3. Find out what else changed

An old export can hide a fix or fake a regression: record or export again with the changed add-on before you judge a difference. Hash `eval` output of all exported fixtures with the old and the new CLI, once as it is and once with `--realize-instances`. The parity run in step 4 leaves the exports in its work folder under `geo/ir`. Explain each changed asset. One that matched Blender before must still match; the parity suite decides, not the hash.

## 4. Run the parity suite

`tools/check_blender_parity.py` compares Blender's own test files and stops on a fixture that no longer passes. Run it with `--verify-codegen`.

- Split it with `--suite` and `--filter` to run parts at the same time, each with its own `--work-dir`. `--filter` is a glob over the whole test id: `'mesh*'`, not `mesh`. A pattern without matches still reports success, so check the `total=` line.
- Put `CARGO_TARGET_DIR` on a local disk. Cargo's locks do not work on network storage, and parallel builds then delete each other's files.
- Compare the status of every fixture with the last release's results, not only the exit code. When a pass turns into a failure, look at what the test object holds in Blender: `expected_object` is a mesh and leaves out instances and curves beside it, so an old pass can be an accident.
- When fixtures improve, run again with `--update-baseline` and regenerate the matrix with `tools/node_matrix.py`. Both feed the numbers in `README.md`.

## 5. Decide about old plugins

Generated plugins call the runtime's functions. Raise `CODEGEN_VERSION` in `crates/bevy_blender_nodes_core/src/lib.rs` when generated code changes, or when a function it calls gives another result. The changelog must then say that every plugin has to be regenerated. A purely additive API change keeps the version; prove it by building a plugin from the last released CLI against the new runtime.

Build folders shared by two checkouts of the same version can reuse each other's old artifacts. Touch the sources or use a separate folder before you trust a comparison.
