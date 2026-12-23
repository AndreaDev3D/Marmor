# Changelog

## Unreleased

- `mat()` takes image textures: colour, opacity, normal, roughness, metallic, AO / ORM, emissive
  and clearcoat maps, with alpha modes and UV placement. `.glb` and `.blend` embed them, `load()`
  reads them back from a `.glb`, and the preview shows them. See
  [Image textures](docs/reference/language-and-formats.md#image-textures).
- **Painting:** 24 ready materials with `smart_mat()`, weathering (`edge_wear`, `dirt`, `dust`,
  `rust`, `scratches`), your own layers with `paint()`, and signs and lettering with `decal()`,
  `text_decal()` and `serial()`. Paint needs no UVs and follows later edits. See
  [Painting](docs/reference/language-and-formats.md#painting).
- Signs and lettering with both `face=` and a 3D `position=` no longer miss the part when a cut has
  left inner walls with that face's name: the point decides.
- **Baking:** `bake()` turns paint and shape into one texture set for a part or the whole scene,
  and `bake(from=high)` carries detail onto a simpler model. `mesh_maps()` shows curvature,
  occlusion and other maps.
- **Game-ready assets:** `game_ready()` makes LODs with their own textures and a collision shape
  within a triangle budget. See
  [Baking and game-ready assets](docs/reference/language-and-formats.md#baking-and-game-ready-assets).
- `game_ready()` keeps moving parts on their pivots under one node named after the asset, and its
  collision shape covers only what stands still.
- Moving parts have LODs too, which follow their part and share each level's textures. In the
  `.glb` a moving part is now an empty node on its pivot that holds `wheel_LOD0`, `wheel_LOD1`, ....
- `game_ready()` makes lighter LODs also when the model is already under `target_tris`.
- `inspect(lint)` no longer reports LODs and collision shapes as parts running into each other.
- Joints that slide now say that their limits are metres in a `.glb`. Models built in metres
  said degrees.
- Texture files for Unity, Unreal, Godot and three.js: export to a folder such as
  `out/unity.textures`.
- The preview gives textured parts highlights and reflections from their metal and gloss.
- `.glb` files write tangents for parts with a normal map.
- Colours can be written `"#RRGGBB"`.
- A macro whose first parameter is a part can follow a pipe: `part | worn(0.4)`.
- `bake(focus=["screen"], focus_scale=4)` gives small screens and labels more texels.
- `text_decal()` warns when the lettering runs off its face.
- The preview sorts see-through surfaces at every pixel, so a liquid in its flask has no streaks.
- Loading a `.glb` whose materials have textures now also brings in those textures and their UVs.
- A PNG that expands to more data than its size needs is refused.

## 0.5.0 (December 2026)

The first release under the name Marmor. Marmor is a modified version of
[Forma](https://github.com/wrong-nebula/sculta) 0.4.5 by wrong-nebula (the
original project is now called Sculta). See [NOTICE](NOTICE).

### The same model on every computer

The same script now gives the same `.obj` and `.glb` geometry, byte for byte,
on Windows, Linux, macOS and in WebAssembly. Before, each system's own maths
library rounded the last digit differently, and that digit could decide a
hole's edge or a whole quad layout.

### Modelling, measured against Blender 5.1

204 of the 206 features in the [comparison with Blender](docs/reference/blender-parity.md)
are complete. New since Forma 0.4.5:

- Open surfaces: `plane`, `circle`, `grid`, fill, bridge, extrude edges, `thicken`.
- A selection language, and moving, rotating or scaling a selection with falloff.
- Bevel and fillet on any edge: miters, custom profiles, weights per edge.
- Modifiers and deformers, curves, text from font files, UV unwrapping and packing.
- Quad remesh, and 32 sculpt brushes with pen pressure.
- `imprint`, `knife` and `connect` for panel lines, with `snap=` for corners that
  come close to an edge.
- `marmor fit`: compare a model with a reference drawing.

Partly done: masks and face sets, and quad remesh. Quad remesh can leave one or
two thin faces beside a hole, and on a flat plate the face count can miss the
number you asked for by up to 17%.

### Clearer failures

- A cut line is never dropped without a word: `imprint`, `connect` and `knife`
  check their result and name the line that could not be cut.
- `thicken`, `shell` and boolean errors name the place, the cause and a call that works.

### Before you upgrade from Forma 0.4.5

- The commands are now `marmor` and `marmor-mcp`, the npm package is `marmor-3d`,
  and scripts end in `.marmor`.
- Many defaults now match Blender, so an old script can produce a different shape.
  Every change, and how to get the old result where there is one, is listed under
  [Behaviour changes](docs/reference/blender-parity.md#behaviour-changes).

### Downloads

Ready-made programs for Windows, macOS (Apple silicon and Intel) and Linux are
attached to the release. Each archive holds `marmor` and `marmor-mcp`. They are
not code-signed, so Windows and macOS may ask you to confirm the first start.
