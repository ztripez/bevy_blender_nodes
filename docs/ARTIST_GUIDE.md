# Artist guide: from Geometry Nodes to a Bevy game

You build a procedural asset in Blender with Geometry Nodes, and the game gets it as a Bevy plugin. The graph is not baked into a mesh. Every input you expose on the modifier becomes a setting the game can change, and changing it rebuilds the asset in the game the same way Blender would, without Blender.

This guide covers what to expose, what stays adjustable in the game, how to export and check an asset, and how to fix the common errors. For the exact modes and inputs each node accepts, see the [node matrix](NODE_MATRIX.md).

## One-time setup

1. Install the exporter extension. In Blender, open **Edit → Preferences → Get Extensions**, choose **Install from Disk** in the top-right menu and pick `bevy_blender_nodes_exporter-<version>.zip`.
2. Make the `bevy-blender-nodes` command-line tool visible to Blender. Extract the CLI archive and add its folder to Blender's `PATH`. The [README](../README.md#linux-x86-64-and-blender-flatpak) shows how to start the Blender Flatpak with it. Without it, saving a plugin fails with *Install the bevy-blender-nodes CLI on Blender's PATH*.
3. Use the extension, the CLI and the game's `bevy_blender_nodes` runtime from the same release. Assets exported by an older release must be exported again.

## Build the asset

- **One object, one Geometry Nodes modifier.** The object you export carries exactly one Geometry Nodes modifier. Any other modifier on it must be disabled in the viewport.
- **The object's own mesh is the input geometry.** Whatever the modifier receives in Blender, the game receives too. A game can also supply its own mesh, for example a building lot. Then your object is a placeholder: give it the attributes that the game will set, under the same names and on the same domains, and try the graph on several shapes.
- **Materials use nodes.** Assign node-based materials, built around Principled BSDF. Set Material and material slots work as in Blender.
- **Use Blender's units and axes.** Model in metres with Z up. The game receives the asset converted to Bevy's Y-up axes.
- **Check the node matrix early.** A node marked partial accepts only some modes or inputs. It is quicker to check before building a large graph around it.

## Choose what to expose

Every input on the modifier's group interface becomes a field on the generated component. The field name is the input name in lower case, with spaces and punctuation turned into `_`: **Top Rail** becomes `top_rail`, **Posts** becomes `posts`. Give inputs distinct, readable names, because programmers type them. Two inputs with the same name are an error. Two whose names differ only in case or punctuation, such as **Top Rail** and **top-rail**, both export, but the second becomes `top_rail_2`, which is easy to confuse.

| Input type | What the game gets | Adjustable in the game? |
| --- | --- | --- |
| Float, Integer, Boolean, Vector | `f32`, `i32`, `bool`, `Vec3` | Yes |
| Color | `Vec4`, with alpha | Yes |
| Rotation | `Vec3` of XYZ Euler angles in radians, as Blender shows them | Yes |
| Menu | `i32`, plus one named constant per menu item, such as `MODE_UP` | Yes |
| Matrix | `Mat4` in Blender's Z-up axes | Yes |
| Input set to read an attribute | Nothing: the graph reads the attribute | — |
| String | The value it had when you exported. The compiler warns. | No |
| Object, Collection | The object or collection it pointed to when you exported | No |

Inputs that change the geometry go on the asset's creation component, and changing one rebuilds what depends on it. Inputs that only reach materials or driven poses go on a separate dynamic component, and the game can change them every frame without a rebuild.

## What stays procedural and what is fixed

**Adjustable in the game:**

- Every exposed input in the table above, including counts, sizes, switches, seeds and menu choices.
- Everything the graph computes from them: fields, attributes, instancing, Random Value, Repeat zones, curves and volumes.
- Time. If the graph uses Scene Time, or a driver uses `frame`, the plugin gets a `scene_frame` input the game advances. It starts at the frame you exported at. Simulation zones recompute from their start frame, up to 1024 steps.
- Supported drivers on transforms, shape keys and material values.

**Fixed when you export:**

- Objects and collections you reference through Object Info, Collection Info or an Object or Collection input. Their meshes and curves are saved with the asset, so the game cannot swap in a different object. A referenced mesh is saved with its modifiers applied.
- String inputs, and the text of String to Curves. Only printable ASCII and the characters already in your strings are exported as glyphs. Text built at run time warns, and characters outside that set appear as missing glyphs.
- Fonts and `.vdb` files. Their contents are packed with the asset, so the files are not needed at run time.

If an artist will want to change something in the game, it has to be a modifier input. Drivers on node sockets inside the tree are not supported. Expose a modifier input instead and drive that.

## Export and check

1. Select the object. In the Geometry or Shader Node Editor, open the sidebar (**N**) and the **Bevy** tab.
2. Click **Save as Bevy 0.20 Plugin...** and choose an output folder. The result is a Rust crate named after the object, such as `bevy_picket_fence_plugin` for *Picket Fence*.
3. If the export fails, Blender shows the error. Each one names the tree and the node, or the modifier input, that caused it. See [Common errors](#common-errors) below.

Saving the plugin shows errors but not warnings. Warnings point out places where the game will behave differently from Blender, such as a String input fixed at export or a tinted metal that Bevy cannot reproduce. To see them, click **Export Bevy Blender Nodes IR (.bbn.json)** in the same panel and run:

```sh
bevy-blender-nodes validate asset.bbn.json
```

Check warnings before handing an asset over, and again after each larger change to the graph.

## Hand it to the game

Send the generated crate folder, or commit it where the game can use it. Tell the programmers which inputs matter and what ranges make sense. They will use something like this:

```rust
commands.spawn(PicketFenceCreationParams {
    posts: 8,
    top_rail: false,
    ..default()
});
```

The defaults are the values the inputs had when you exported, so an unchanged asset looks exactly like your Blender file.

### Parts the game can recognize

Every instance in the result is an object of its own in the game, so programmers can attach things to it: a light on a lamp, a script on a door. When the asset is rebuilt, the game looks for the same parts again. By default it goes by the name of the instanced object and counts: the third post stays the third post. If you insert a post in front of it, the attached things move to its neighbour.

To avoid that, use **Set ID** on the instances, or on the points before Instance on Points, with a value that stays with the part, such as an index along the full length. The game then finds each part by its ID. The point distribution nodes write such IDs themselves.

## When to export again

| You changed… | Export again? |
| --- | --- |
| Only the value of an exposed input | No. The game sets it. |
| The node tree, its groups, or which inputs are exposed | Yes |
| A referenced object, collection, font, image or `.vdb` file | Yes |
| A material's nodes | Yes |
| The release of the extension, CLI or runtime | Yes, for every asset |

## Materials: what to expect

The colours, textures and material values your shader nodes compute match Blender. The lighting comes from Bevy's renderer, not Cycles or EEVEE, so some looks differ:

- Very rough glossy surfaces come out brighter in Bevy.
- Sheen, coat and anisotropy look different.
- Fine procedural textures shimmer more at a distance, because Bevy takes one sample per pixel where EEVEE takes many.
- Displacement moves the vertices, but the surface keeps its undisplaced normals, so the displacement shows mostly in the silhouette. Bump does not have this problem.
- A material that uses EEVEE's own Material Output renders the Cycles one, or the shared one.

[`tools/render-parity/README.md`](../tools/render-parity/README.md) measures each difference against EEVEE.

## Keep it fast

A rebuild costs about as much as the same graph costs in Blender, and it runs on the CPU.

- Expect the game to change geometry inputs on spawn or on an edit, not every frame on a heavy graph. The game can also rebuild an asset [in the background](../README.md#compile-your-own-object), so that a heavy one does not hold up a frame. It then shows its new shape a little later.
- Material-only inputs are cheap to change at any time.
- When an input changes, only the nodes that depend on it run again. Connect an input as late in the graph as you can, and keep parts with different inputs in separate branches that you join at the end. `bevy-blender-nodes inspect asset.bbn.json` lists the regions of the graph and the inputs of each.
- Repeat zones and Simulation zones re-run in full on each rebuild. Keep their iteration counts reasonable.
- Instance repeated parts rather than realizing them where you can. Shared meshes stay shared in the game.

## Common errors

Errors appear in Blender's status bar, and in full in the **Info** editor. Most name the tree and node, or the object, at the front.

| Message contains | What it means | Fix |
| --- | --- | --- |
| `expected one Geometry Nodes modifier` | The object has no Geometry Nodes modifier, or more than one. | Keep exactly one. |
| `additional enabled modifiers are outside the export profile` | Another modifier is enabled on the exported object. | Disable it in the viewport, or move its effect into the node tree. |
| `exposed input names must be distinct` | Two modifier inputs have the same name. | Rename one. |
| `geometry-node socket drivers are unsupported; expose a modifier input` | A driver sits on a socket inside the tree. | Expose a modifier input and drive that. |
| `which is neither one of its variables nor` | The expression uses a name Blender has no value for, often a misspelled driver variable. | Correct the expression, or add the variable to the driver. |
| `this export does not state the frame it was saved at` | The asset was exported before 0.2.2. | Export it again with the current extension. |
| `muted zone nodes are unsupported`, `muted nodes require bypass wiring` | A muted node has no pass-through Blender can describe as a link. | Delete the node, or unmute it. |
| `unsupported Object Info target type` | Object Info points at something other than a mesh, curve, `CURVES` object or empty. | Convert the target, or reference its mesh. |
| `Object Info targets support one enabled Geometry Nodes modifier` | A referenced curve object has other modifiers. | Apply them, or move them into its node tree. |
| `a node-based surface material is required` | A material does not use nodes. | Enable **Use Nodes** on it. |
| `cannot measure the glyph` | String to Curves needs a character the font lacks. | Change the font or the text. |
| `[Error] Tree::Node (…): … unsupported` | That node is used in a mode or with an input the compiler does not handle. | Check the node's row in the [node matrix](NODE_MATRIX.md) and pick a supported mode, or build the effect another way. |
| `this export does not hold the material slots of its objects` | The asset uses material indices and was exported before 0.3.0. | Export it again with the current extension. |
| `unsupported project schema` | The asset was exported by an older release. | Export it again with the current extension. |

An error means the asset would not have matched Blender, so nothing is produced. A warning means it was produced but differs in the way the warning describes.
