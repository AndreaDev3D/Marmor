# Changelog

## Unreleased

- **USD export:** `.usdz` and `.usda` work wherever `.glb` does: parts with their pivots and joints, the real
  polygons, all UV maps, materials with their images, levels of detail as a variant set, the
  collision shape and bones with weights. See [USD](docs/reference/language-and-formats.md#usd).
- **Animation clips:** `animate("open", "door", [(0, 0), (1.2, 80)])` moves a part on its joint, and
  `turn=`, `move=` and `scale=` move a bone. Several clips fit in one `.glb` or USD file, `loop=true` closes
  a clip cleanly, and `game_ready()` keeps them. The view `iso@open:0.8` shows a pose and `iso@open` four
  moments of the clip. See [Animation clips](docs/reference/language-and-formats.md#animation-clips).
- **Three times as fast:** four textured game assets that took 86 to 132 s to build now take 27 to 42 s on a
  six-core PC, with the same geometry. Rays go through a wider tree, noise is remembered from one texel to the
  next, edge wear and dirt look up only the edges near them, booleans and checks skip what a step
  did not change, and more of the work runs on every core.
- **Where the time goes:** `marmor eval --timings` lists the slowest lines and operations of a script.
- **Hand-laid cages:** `polyhedron(points, faces, tags=, weights=)` builds a mesh from its points and
  faces, with named faces and bone weights, for characters whose edge loops are planned.
- **Rigged game assets:** `game_ready()` keeps the bones and weights of a character on every level of
  detail, and the `.glb` holds one skeleton that all levels and all parts share. Before, the levels
  came out without bones.
- **Soft colour changes:** `paint(..., mask="noise", softness=0.5)` fades the noise gradually, for skin,
  shell and rock. The fixed narrow edge looked like camouflage at full texture size.
- **Paint strokes that lie on the surface:** `paint(..., stroke=, snap=true)` lays the points of a stroke, and
  the stretches between them, on the part. A crack or a stripe no longer breaks up where the surface is
  rounder than the list of points.
- **Faster bakes with many strokes:** strokes far from a texel are ruled out at once. A creature's skin with
  18 stroke layers took 67 s where it took 111 s, with the same bytes.

### Fixed

- **Bones of a part with a pivot:** the `.glb` placed the skeleton off by the pivot, so the part bent about
  the wrong points.
- **Edge wear on small parts:** a face counted as a narrow, fully worn chamfer when it was narrower than
  the widest paint effect anywhere in the model (often `dirt`), so bolts, rails and grips came out
  covered in pale chips. Each layer now measures faces against its own width.
- **Parts that hang over others in a bake:** `bake(from=)` and `game_ready()` painted a cuff, a strap or a hem
  onto the surface under it when the gap was small. Each point of the detailed model now goes to the
  surface it is nearest to.
- **Open shells in game assets:** the lower levels of a model with open surfaces (armour plates, leaves)
  were reported as broken solids. They stay surfaces now.

## 0.7.0 (December 2026)

Large buildings stay sharp up close, organic models are sculpted and baked, and agents get a
catalogue of nine skills.

- **Skills for AI agents:** the single `SKILL.md` is now a core skill plus eight topics in
  [`skills/`](skills): modeling, organic shapes, working from a reference picture, topology, UVs and custom
  textures, texturing, environments and game assets. `marmor skills` lists them, prints one or
  copies all to where agents look (`--install`), in the native program and in npm. The repository
  is also a Claude Code plugin marketplace. Every recipe in the skills is tested.
- **Large surfaces that stay sharp up close:** `tile_sheet()` and `trim_sheet()` bake a material
  or a set of strips once and `uv_tile()` / `uv_trim()` repeat them at their real size, so a wall
  of 20 m is as sharp as a crate. `game_ready()` keeps those parts out of the atlas and stores
  each sheet once. See
  [Tiles, trim sheets and texel density](docs/reference/language-and-formats.md#tiles-trim-sheets-and-texel-density).
- **Shadows for large models:** `game_ready()` bakes the ambient occlusion of a model with
  repeating textures into one small map on a second UV set (`occlusionTexture.texCoord = 1`), so
  its corners and contacts are dark while its walls stay sharp. The set has no overlaps, so an
  engine can bake its light on it too. `ao_map=false` leaves it out.
- **Texel density:** `texel_density()` reports pixels per metre for every part and the distance
  from which it looks sharp; `texel_density(512)` in a pipe sets it.
- **Your own textures:** `uv_fit()` puts a picture, or a rectangle of it in pixels, on chosen faces
  the right way up and undistorted; `mat(..., shared=true)` keeps it out of the bake.
- **Overlay pictures:** add `+wire` to any view (`iso+wire`) for the mesh over the finished
  render, `+tris` for the triangles an engine draws, `+clay`, or `+density` for a colour map of
  texture sharpness. `marmor render --eye X,Y,Z --look X,Y,Z` takes a first-person picture, and
  `--mode blur` colours what would look blurred from there.
- **Organic shapes:** a distance field turns into a smooth mesh without grid marks, and faster.
  Sculpt strokes only touch what lies under the brush, and `stroke=[[...], [...]]` takes many
  strokes in one call. The paint masks `crevices` and `ridges` find the grooves and raised lines
  of a sculpt (`width=`), and `stretch=(x, y, z)` draws noise out along a limb.
- `sheet(..., uv=true)` gives a leaf or petal its own UVs, and `mapping="uv"` paints on them.
- **Flat plates stay flat in game assets:** `game_ready()` weights its shading by face area at
  every level. Before, it replaced the shading of the model, and a plate with a small bevel looked
  slightly puffy or creased.
- `game_ready()`: automatic lower levels keep parts that would lose their shape, such as plain
  walls; flat parts no longer stop `collision="convex_parts"`; textures are compressed on all
  cores.
- A bake makes new UVs when a remesh has left the old ones in scraps, and a remesh warns when it
  breaks up an image texture.
- `load()` keeps the UVs of a `.glb` without images and of an `.obj`, so a texture that comes as a
  separate file goes where it was painted.
- Joining or cutting a part no longer stretches the texture on the flat faces next to the join.
  This also corrects the default UV map, so untextured models can export slightly different UVs
  there; their shape is unchanged.
- Two unnamed `inst` copies of the same part no longer replace each other.

## 0.6.0 (December 2026)

Marmor can now paint a model, bake its textures and turn it into a game asset, in one script and
without Blender or a GPU.

- `mat()` takes image textures: colour, opacity, normal, roughness, metallic, AO / ORM, emissive
  and clearcoat maps, with alpha modes and UV placement. `.glb` and `.blend` embed them, `load()`
  reads them back from a `.glb`, and the preview shows them. See
  [Image textures](docs/reference/language-and-formats.md#image-textures).
- **Painting:** 24 ready materials with `smart_mat()`, weathering (`edge_wear`, `dirt`, `dust`,
  `rust`, `scratches`), your own layers with `paint()`, and signs and lettering with `decal()`,
  `text_decal()` and `serial()`. Paint needs no UVs and follows later edits. See
  [Painting](docs/reference/language-and-formats.md#painting).
- **Baking:** `bake()` turns paint and shape into one texture set for a part or the whole scene,
  and `bake(from=high)` carries detail onto a simpler model. `mesh_maps()` shows curvature,
  occlusion and other maps.
- **Game-ready assets:** `game_ready()` makes LODs with their own textures and a collision shape
  within a triangle budget. See
  [Baking and game-ready assets](docs/reference/language-and-formats.md#baking-and-game-ready-assets).
- `game_ready()` keeps moving parts on their pivots under one node named after the asset, and its
  collision shape covers only what stands still.
- Moving parts have LODs too, which follow their part and share each level's textures. In the
  `.glb` a moving part is an empty node on its pivot that holds `wheel_LOD0`, `wheel_LOD1`, ....
- Joints that slide now say that their limits are metres in a `.glb`. Models built in metres
  said degrees.
- Texture files for Unity, Unreal, Godot and three.js: export to a folder such as
  `out/unity.textures` (native programs only).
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
