---
name: marmor-performance
description: Budgets that hold on each platform for models made with Marmor - triangles, texture sizes and memory, draw calls, materials, bones and weights, LOD levels and when to switch, texel density per kind of game, glass and leaves (overdraw), collision shapes, Nanite, and what changes for PC and console, phones, the web, VR, Roblox and film. Also how to read the game_ready report and --timings, and how to speed up a slow script. Use when the user asks how many triangles or polygons a model may have, asks for optimization, LODs, texture budget, VRAM, draw calls, frame rate or FPS, mobile, web, Quest or Roblox limits, or says a model is too heavy, the game stutters, the file is too large or the build is slow.
---

# Budgets and Speed

A budget belongs to a frame, not to a model: the scene's triangles, draw calls and texture memory are shared by everything in view. Ask three things first: **which device, how close does the camera get, how many of these are on screen at once?** Then use the tables, and measure in the engine on the weakest device. Making the asset (`game_ready`, joints) is in `marmor-game-assets`, buildings in `marmor-environments`, stills and film in `marmor-film-assets`.

## 1. Budgets per Platform

| Platform | Triangles in view | Draw calls in view | Other limits |
|---|---|---|---|
| Meta Quest 3, 3S | 1.3 to 1.8 million | 200 to 300 with a busy simulation, 400 to 600 medium, 700 to 1,000 light | 72 frames per second or more |
| Meta Quest 2, Pro | 0.75 to 1 million | 80 to 200, 200 to 300, 400 to 600 | the same |
| PC headset | 1 to 2 million | 500 to 1,000 | 90 frames per second (Rift) |
| Phone or tablet, Unreal | up to 500,000 | up to 700 | 30 frames per second on an iPad 4 and iPad Air; 75 bones per mesh section |
| Web page, one product, phone | 150,000 | under 20 | file 3 MB, textures 2K |
| Web page, one product, desktop | 250,000 | under 100 | file 3 MB, textures 2K |
| Web, one of many products; banner | 40,000; 30,000 | under 5 | file 1 MB, 1K; 500 KB, 512 px |
| Roblox | 20,000 per mesh; a whole body 10,742 (head 4,000, torso 1,750, each arm or leg 1,248) | | 4 bones per vertex; textures up to 4096 px, Marketplace items 2048 px |
| PC and console | no figure in the Unreal or Unity manual | | measure; section 7 for Nanite |

These are the makers' own guides, not laws. The Unreal phone figure is old: a phone demo by Arm ran at 30 frames per second with 210,000 triangles. The web figures are Khronos' publishing targets of 2020.

**From the frame to one model:** divide by what is in view and keep half back for characters, effects and interface. A Quest 3 room with 60 props: 1.5 million / 2 / 60 = 12,500 each on average. A mug takes 500, so the machine in the middle can have 40,000.

**65,535 vertices per mesh** is the safe maximum on phones (16-bit indices). The file has more than `V=` says: a vertex is stored again at every hard edge, texture seam and material. The bench below: `V=604`, 1,248 in the `.glb`.

## 2. How Many Triangles Are Worth It

Triangles smaller than about 10 pixels cost much and show nothing: Google and Arm ask for more than 10 pixels each on phones. On a 1080-line screen with a 60 degree view, one metre is `935 / distance` pixels high. About half of a model faces away, so this is the most a model 1 m across can use:

| Distance | Share of the screen height | Pixels covered | More triangles than this are wasted |
|---|---|---|---|
| 2 m | 43 % | 219,000 | 44,000 |
| 5 m | 17 % | 35,000 | 7,000 |
| 10 m | 9 % | 8,700 | 1,750 |
| 20 m | 4 % | 2,200 | 440 |
| 50 m | 2 % | 350 | 70 |

For a model of size s multiply by s x s; for a 4K screen by 4. This is an upper limit, not a target: a crate with bevelled edges needs 44 triangles at any distance.

**Where they go:** outline first, then edges that catch light. Long thin triangles cost more than square ones, and far away every bevel turns into them: drop the bevels first.

## 3. Levels of Detail

- **Halve per step.** Google and Arm ask for 50 % per level; Unreal's built-in groups use 50 % and four levels (six for high detail, one for foliage and far scenery). Marmor's default is `lods=[1.0, 0.5, 0.2]`.
- **No levels** for a crate of 44 triangles or a camera that never moves.
- **When to switch:** where the change is smaller than a pixel: `distance = 935 x change in metres`. A bevel of 6 mm is one pixel at 5.6 m, a gap of 50 mm at 47 m.
- **Engines ask for a share of the screen height**, not metres: share = `0.87 x size / distance`. Unreal's automatic setting splits the screen evenly, 67 % and 33 % for three levels: a 1 m prop would drop to its last level at about 2.6 m. Type in your own values.

**Automatic or by hand?** Simplifying works on round, solid things. It fails on slats, rails, spokes and grids: the bench below, given to `game_ready` with `lods=[1.0, 0.36, 0.06]`, stopped at 388 triangles instead of 74: with fewer the slats lose their shape. By hand, the last level is a board:

```marmor
# Park bench, 1.5 m: three levels made by hand from one set of places. Previews show level 0 only.
units("m")
_iron = extrude2d([(-0.24,0),(-0.18,0),(-0.15,0.37),(0.13,0.37),(0.17,0),(0.23,0),(0.2,0.42),(0.33,0.84),(0.28,0.86),(0.13,0.42),(-0.24,0.42)], -0.025, 0.025)
  | rot(90, 0, 90)
_irons = _iron | move(-0.6, 0, 0) | add(_iron, at=[(0.6, 0, 0)]) | mat("iron", color="#2F3437", metallic=0.6, roughness=0.5)
_slat = box(1.5, 0.07, 0.03) | mat("wood", color="#8A5A34", roughness=0.7)
def bench(s) = _irons
  | add(s, at=[(0, 0.085*i-0.2, 0.433) for i in range(4)], material_mode="transfer")
  | add(s | rot(71.2, 0, 0), at=[(0, 0.166+0.0387*i, 0.566+0.1136*i) for i in range(3)], material_mode="transfer")
bench_LOD0 = bench(_slat | bevel(all, 0.006, 2)) | bake(512)
bench_LOD1 = bench(_slat) | bake(256)
bench_LOD2 = box(1.5, 0.33, 0.03, at=(0, -0.0725, 0.433)) | add(box(1.5, 0.44, 0.03) | rot(71.2, 0, 0) | move(0, 0.184, 0.626)) | mat("wood", color="#7A5033", roughness=0.7)
  | add(box(0.05, 0.41, 0.42, z0=0, at=(-0.6, -0.02, 0)) | mat("iron", color="#2F3437"), at=[(0, 0, 0), (1.2, 0, 0)], material_mode="transfer") | bake(64)
```
1,228, 444 and 104 triangles, one draw call each. Level 1 only drops the 6 mm bevels: use it from 6 m. Level 2 closes the 50 mm gaps of the back: from 45 m. Parts called `..._LOD1` and up stay out of the preview; to look at one, copy it to another name (`look = bench_LOD2`).

## 4. Textures and Memory

A texture's file size is not its memory. On the graphics card a picture takes a fixed number of bits per pixel, and the smaller copies for distance (mipmaps) add a third:

| Format | Where | Bits per pixel |
|---|---|---|
| Uncompressed RGBA | PNG and JPEG in a `.glb` end up like this | 32 |
| BC7, BC5, BC3 | PC, console: colour with alpha; normals; older | 8 |
| BC1 | PC, console: colour, ORM | 4 |
| ASTC 4x4, 6x6, 8x8 | Phones, headsets | 8, 3.56, 2 |

One set = colour + normal + ORM (occlusion, roughness, metal in one picture), in MB with mipmaps:

| Size | Uncompressed | BC7 for all | BC1 + BC5 + BC1 | ASTC 6x6 | ASTC 8x8 |
|---|---|---|---|---|---|
| 512 | 4 | 1 | 0.7 | 0.4 | 0.25 |
| 1024 | 16 | 4 | 2.7 | 1.8 | 1 |
| 2048 | 64 | 16 | 10.7 | 7.1 | 4 |
| 4096 | 256 | 64 | 42.7 | 28.4 | 16 |

(`width x height x bits / 8 x 4/3 / 1,048,576`, times three.) One step up in size is four times the memory; an unneeded fourth picture is a third more.

- **Engines compress on import:** check that it is on (Unity does not for pictures inside a `.glb`: export `.gltf`, `marmor-engines`, section 3), and that ORM and normals are not marked as sRGB colour. **A web page does not:** convert the finished `.glb` with a glTF tool to KTX2 (Basis Universal), which is unpacked to whatever format the device has. Marmor writes PNG only.
- **Save where nobody looks:** ORM at half size is hard to see. Several small props can share one sheet: `bake()` over the whole scene.
- 4096 px is the largest size every WebGL device must take.

**Texel density**, the pixels of texture per metre of surface:

| Game | Common value | Sharp from (1080p) |
|---|---|---|
| First person | 1,024 px per m | 0.9 m |
| Third person | 512 | 1.8 m |
| From above, strategy | 256 or less | 3.7 m |
| Roblox, by its own size table | 183 (256 px for 5 studs, 1.4 m) | 5.1 m |
| 512 in a Quest 3 headset | | 2.8 m: 25 pixels per degree against 16 on that monitor |

`texel_density()` measures the scene; the report below gives it for a finished asset. Weapons and faces take several times the table value: `marmor-weapons-props`.

## 5. Read the Report

```marmor
# Gas bottle, 0.60 m high: body and collar in one mesh, handwheel on its own pivot.
units("m")
_steel = revolve([(0,0.02),(0.09,0.02),(0.13,0.045),(0.15,0.09),(0.15,0.36),(0.13,0.42),(0.08,0.455),(0.03,0.465),(0,0.465)], segs=32)
_foot = revolve([(0.108,0),(0.115,0),(0.115,0.05),(0.108,0.05),(0.108,0)], segs=32)
_collar = revolve([(0.093,0.435),(0.1,0.435),(0.1,0.6),(0.093,0.6),(0.093,0.435)], segs=32)
  | cut(box(0.09, 0.3, 0.07, at=(0, 0, 0.555)) | bevel(boundary(front), 0.015, 2))
_valve = cyl(0.014, 0.075, segs=16, at=(0, 0, 0.495)) | add(cyl(0.009, 0.05, segs=12) | rot(90, 0, 0) | move(0, -0.03, 0.505))
bottle = _steel | add(_foot) | add(_collar) | add(_valve) | smart_mat("painted_steel", color="#B5452E", wear=0.3, rust=0.1, dirt=0.3)
handwheel = cyl(0.026, 0.014, segs=16, at=(0, 0, 0.5395)) | bevel(top_rim, 0.003, 1) | smart_mat("blackened_steel")
  | joint("bottle", "revolute", axis="z", limits=(0, 360), pivot=(0, 0, 0.5395))
game_ready(target_tris=1800, texture_size=512, lods=[1.0, 0.4, 0.15], name="gas")
```
```text
query: game_ready 'gas': 1290 -> 1290 tris, 2 draw call(s), collision 122 tris, textures 6.0 MB uncompressed, silhouette match 100.0 % (worst of front/right/top/iso); texture 462 px per m (from 423 to 483), looks sharp from 2.0 m away (1080p, 60 deg); LOD0 1290 tris, 512x512 px, 45 islands covering 57 %, ...; LOD1 522 tris, 256x256 px, ...; LOD2 208 tris, 256x256 px, ... 4.0 % of texels found no source; 1 moving part(s) kept separate, each with its own lower levels
```

| Part of the line | Meaning | Act when |
|---|---|---|
| `1290 -> 1290 tris` | Before and after `target_tris`, all of level 0 with moving parts | Far under the target: spend them on the outline or lower the target |
| `2 draw call(s)` | One for all that stands still, one per moving part, one per see-through or shared material | More than the player could notice moving |
| `collision 122 tris` | All hulls together | Over 255 for one hull |
| `textures 6.0 MB uncompressed` | All levels, with mipmaps. Divide by 4 for BC7, by 9 for ASTC 6x6 | Over your share of the memory |
| `silhouette match` | Worst outline against your model, level 0 | Under 99 % |
| `looks sharp from 2.0 m` | 935 / density | The player gets closer |
| `covering 57 %` | Used part of the sheet | Under 40 % with few islands: too many thin strips |
| `found no source` | Texels that took a neighbour's colour | Over a few % on level 0 or 1: raise `cage` |

This bottle has two draw calls because its wheel turns. If nobody turns it, delete the `joint` line and it is one.

## 6. Draw Calls: Merge or Repeat

A draw call is one mesh with one material. Three ways to fill a shelf with 54 tins:

| Way | Meshes in the file | Draw calls | Size | Marmor |
|---|---|---|---|---|
| 54 parts, or `inst` in an engine without instancing | 1 shared | 55 | 21 KB | 0.01 s |
| `inst`, engine draws copies together | 1 shared | 2 | 21 KB | 0.01 s |
| Merged with `add(at=[...])` | 1 large | 2 | 516 KB | 1.5 to 2.2 s |

```marmor
# Shelf bay with 54 tins: one tin in memory, 54 places.
units("m")
_tin = revolve([(0,0),(0.036,0),(0.0375,0.003),(0.036,0.006),(0.036,0.104),(0.0375,0.107),(0.036,0.11),(0,0.11)], segs=20)
  | mat("tin", color="#B9402E", metallic=0.2, roughness=0.4)
tins = inst(_tin, at=[(0.1*(i-9*floor(i/9))-0.4, 0.1*floor(i/9)-0.1-0.3*floor(i/27), 0.12+0.4*floor(i/27)) for i in range(54)], name="tin")
_side = box(0.02, 0.34, 0.8, z0=0)
shelf = _side | move(-0.49, 0, 0) | add(_side | move(0.49, 0, 0)) | add(box(0.97, 0.34, 0.02), at=[(0, 0, 0.11), (0, 0, 0.51)])
  | mat("board", color="#A77B4E", roughness=0.7)
```
- **Repeat** what appears often, and switch instancing on in the engine. In Unity that is a box on the material, and it works only where the SRP Batcher does not take over. **Merge** what always stands together, such as the shelf's own boards.
- Merged tins cannot be hidden, picked up or dropped to a lower level one by one.
- `game_ready` refuses `inst` copies: finish the tin and the shelf as two assets and place them in the engine.
- One material per asset. Colour differences belong into the baked texture, not into a second material.

## 7. Nanite and Other Virtual Geometry

Nanite (Unreal) picks the triangles it needs for the pixels on screen, so section 2 and the levels of section 3 no longer decide. What changes for a Marmor model:

- **Export the good mesh:** real bevels and bolts instead of a normal map, `lods=[1.0]`, `target_tris` above your count. Unreal makes a simple fallback mesh for ray tracing itself.
- **Watch the ratio of vertices to triangles.** Epic calls 2 vertices per triangle a warning sign: too many hard edges or texture seams. Smooth with `smooth(30)`, or bevel; do not leave a dense mesh flat-shaded.
- **Leaves and grids as real geometry**, not as cards with holes: cut-out pixels cost nearly as much as drawn ones. Hair, grass and dense leaves gain less, because they are hard to simplify.
- **Not possible:** see-through materials, mesh decals, morph targets, forward rendering, headsets in stereo, MSAA. Keep the glass a separate, normal mesh.
- Cost now comes from materials, instances (16 million at most) and screen size. Texture memory and collision count as before.
- Where there is no Nanite (phones, headsets, web, Roblox), sections 2 and 3 count.

## 8. Glass, Leaves and Overdraw

A see-through surface hides nothing: everything behind it is drawn, then the glass on top, once per layer. The cost is **pixels covered times layers**, not triangles: a pane of 12 triangles in front of the camera is dearer than a car across the street.

- **As few layers as possible.** `double_sided=false` (the default) draws only the side facing the camera, so a solid pane counts once. A closed lamp glass counts once, a drinking glass with an inner wall twice.
- **One part, one material for all panes** that do not move, as below.
- **Cut-out (`alpha_mode="mask"`) before see-through (`"blend"`)** for leaves, fences and grids: it needs no sorting. Cut the card to the leaf: empty corners are paid for as well. Meta measured almost 80 % more graphics time per frame with see-through avatars than with cut-out ones, on a PC headset.
- **At distance, make glass solid:** dark, smooth, part of the baked mesh. One draw call less and no layers.

## 9. Collision

- **Moving things: simple shapes.** Boxes, spheres and capsules first, then convex hulls. Unity takes at most 255 triangles in a convex collider. Unreal cannot simulate an object that uses its full mesh as collision.
- **A hull closes every opening.** `collision="convex_parts"` makes one hull per part of your script, so the way you split the script is the collision. All steel of this shelter in one part gave a hull of 11.8 cubic metres: nobody could walk in. One part per wall gives 0.98, in 94 triangles. `game_ready` merges the parts into one mesh either way.

```marmor
# Bus shelter, 3.0 x 1.5 m: one glass part, and a collision hull per wall instead of one round everything.
units("m")
_post = box(0.06, 0.06, 2.3, z0=0)
_rail = box(1.41, 0.04, 0.04)
def steel(p) = p | mat("steel", color="#3C4A50", metallic=0.6, roughness=0.45)
back = steel(_post | move(-1.47, 0.72, 0) | add(_post, at=[(0, 0.72, 0), (1.47, 0.72, 0)])
  | add(_rail, at=[(-0.735, 0.72, 0.3), (0.735, 0.72, 0.3), (-0.735, 0.72, 2.1), (0.735, 0.72, 2.1)]))
side = steel(_post | move(-1.47, -0.72, 0) | add(box(0.04, 1.38, 0.04), at=[(-1.47, 0, 0.3), (-1.47, 0, 2.1)]))
corner = steel(_post | move(1.47, -0.72, 0))
roof = steel(box(3.2, 1.7, 0.08, at=(0, 0, 2.34)) | bevel(all, 0.015, 2))
_pane = box(1.41, 0.01, 1.76, at=(0, 0.72, 1.2))
glass = _pane | move(-0.735, 0, 0) | add(_pane, at=[(0.735, 0, 0)]) | add(box(0.01, 1.38, 1.76, at=(-1.47, 0, 1.2)))
  | mat("glass", color=(0.8, 0.9, 0.92, 0.25), roughness=0.05)
game_ready(target_tris=600, texture_size=256, lods=[1.0], collision="convex_parts", name="shelter")
_person = cyl(0.3, 1.8, at=(0.4, 0, 0.95))
clearance(_person, shelter_collision)
```
The last line tests it: a person of 1.8 m stands inside with 0.39 m to spare.

## 10. Bones

- **4 weights per vertex** is the common limit: Roblox and Unreal's `.glb` import stop there. Unreal itself takes 4 or 8 by default, 12 at most; Unity's quality setting is 1, 2, 4 or unlimited.
- **Bones per mesh section in Unreal:** 75 on phones, 256 without a project setting. Roblox: 15 for the body, up to 37 more for fingers, shoulders and spine.
- Use fewer on lower levels: a finger 16 mm wide is 1.5 pixels at 10 m. Machines need one bone with weight 1 per part. See `marmor-characters`.

## 11. Keep the Build Fast

`marmor eval --timings --scene model.marmor` prints the slowest lines, then the slowest operations:

```text
timings: 1.61 s in 8 statement(s)
  slowest statements:
       1.54 s  95.7 %  line 11: game_ready
      54.0 ms   3.4 %  line 8: bottle
  by operation, without the operations inside:
     883.9 ms  54.9 %  bake: paint the texels (3x)
     504.8 ms  31.3 %  bake: occlusion rays (3x)
```

The model of section 5 takes 0.06 s, its textures the rest: 1.6 s at 512 px, 4.1 s at 1024, 17 to 22 s at 2048. At 512 px, one level (`lods=[1.0]`) saves 0.4 s, `samples=1` 0.6 s (rough edges), `ao_rays=8` 0.2 s (grainy shadows).

- **Work with `--draft`** (MCP: `draft: true`): every texture at most 512 px, quick shadows, same script. A part with thousands of islands that do not fit there gets as much as they need. Run without it once, at the end.
- **A finished bake is kept on disk.** The same script again, for another view, another file or a change on another part, takes it from there in a fraction of a second. So change one part at a time, ask for more pictures freely, and put what you still try out in a part of its own. `marmor cache` shows the folder, `--no-cache` bakes anew.
- **Look before you bake:** shape, proportions and joints are judged in plain pictures (`iso`, `+wire`, `+rig`), which need no textures. Write `bake()` or `game_ready()` when the shape is right.
- **All cutters in one call:** 64 round holes with `at=[...]` take 0.4 s, in 64 separate `cut` lines 0.9 s; 256 holes in one call 0.6 s. For thousands, cut one row or one tile and repeat that, because each `cut` works on the whole part it gets:

```marmor
# Air grille, 400 x 400 mm with 256 holes: cut one row, repeat the row, place the grille six times.
units("mm")
_row = box(352, 22, 3) | cut(cyl(8, 10, segs=6), at=[(22*i-165, 0, 0) for i in range(16)])
_field = _row | move(0, -165, 0) | add(_row, at=[(0, 22*i-165, 0) for i in range(1, 16)])
_plate = _field | add(box(400, 24, 3), at=[(0, -188, 0), (0, 188, 0)]) | add(box(24, 352, 3), at=[(-188, 0, 0), (188, 0, 0)])
  | mat("grille", color="#8D9499", metallic=0.8, roughness=0.4)
grilles = inst(_plate, at=[(450*(i-3*floor(i/3)), 450*floor(i/3), 0) for i in range(6)], name="grille")
```
- **Few `segs` before a boolean:** a 6 mm hole in a prop needs 12, not 32. Bevel after the cuts, once.
- **`inst` for copies:** a copy costs almost nothing; `array` and `add` build every one. `join` instead of `add` where nothing touches.
- `boolean: ...` on top of the list means too many or too fine cutters; `bake: ...` a texture too large for a trial; `| subsurf` or `| remesh` one level too many for a trial.

## Before You Hand Over

- [ ] The reply names the device, the viewing distance, the number on screen and the source of the budget
- [ ] Report line: triangles, draw calls and MB inside this asset's share; MB also given for the compressed format
- [ ] `looks sharp from` is not farther than the player gets
- [ ] Each level has about half the triangles of the one before; the lowest was looked at from its real distance (`marmor render --scene --eye ... --look ... --fov 60 --size 1920x1080`)
- [ ] Every draw call beyond the first has a reason: it moves, it is see-through, or it repeats
- [ ] Openings are open: `clearance(_person, name_collision)` says CLEAR; no hull over 255 triangles
- [ ] Glass is one part, one-sided, and solid in the last level
- [ ] No promise about frame rate: Marmor does not measure it. Say what to test on the device

## Sources

- Headsets: [Meta, Unity performance](https://developers.meta.com/horizon/documentation/unity/unity-perf/), [Quest 3 pixels per degree](https://developers.meta.com/horizon/resources/device-optimization-comparison/), [masked against translucent](https://developers.meta.com/vr/blog/translucent-vs-masked-rendering-in-real-time-applications/)
- Phones: [Android and Arm, geometry](https://developer.android.com/games/optimize/geometry), [textures](https://developer.android.com/games/optimize/textures), [Unreal, mobile](https://dev.epicgames.com/documentation/unreal-engine/performance-guidelines-for-mobile-devices-in-unreal-engine)
- Web: [Khronos publishing targets](https://github.com/mlimper/3DC-Asset-Creation/blob/main/asset-creation-guidelines/full-version/sec99_PublishingTargets/PublishingTargets.md), [WebGL practices](https://developer.mozilla.org/en-US/docs/Web/API/WebGL_API/WebGL_best_practices)
- Roblox: [meshes](https://create.roblox.com/docs/art/modeling/specifications), [bodies](https://create.roblox.com/docs/art/characters/specifications), [textures](https://create.roblox.com/docs/art/modeling/texture-specifications), [units](https://create.roblox.com/docs/physics/units)
- Formats: [block compression](https://learn.microsoft.com/en-us/windows/win32/direct3d11/texture-block-compression-in-direct3d-11), [per platform](https://docs.unity.com/en-us/engine/current/manual/materials-and-shaders/textures/textures-getting-started/texture-compression-formats/texture-choose-format-by-platform). Density: [Maxon](https://help.maxon.net/c4d/2027/en-us/Content/html/Texel_Density.html)
- Unreal: [levels](https://dev.epicgames.com/documentation/unreal-engine/static-mesh-automatic-lod-generation-in-unreal-engine), [screen size](https://dev.epicgames.com/documentation/unreal-engine/creating-and-using-lods-in-unreal-engine), [Nanite](https://dev.epicgames.com/documentation/unreal-engine/nanite-virtualized-geometry-in-unreal-engine), [Nanite content](https://dev.epicgames.com/documentation/unreal-engine/working-with-naniteenabled-content), [transparency](https://dev.epicgames.com/documentation/unreal-engine/using-transparency-in-unreal-engine-materials), [collision](https://dev.epicgames.com/documentation/unreal-engine/simple-versus-complex-collision-in-unreal-engine), [skinning](https://dev.epicgames.com/documentation/unreal-engine/skeletal-mesh-rendering-paths-in-unreal-engine), [weights in glTF import](https://forums.unrealengine.com/t/interchange-gltf-importer-truncates-skeletal-mesh-bone-influences-to-4-per-vertex/2745391)
- Unity: [LOD Group](https://docs.unity.com/en-us/engine/6000.7/manual/analysis/graphics-performance-profiling/lod/lod-group/class-lodgroup), [instancing](https://docs.unity3d.com/6000.4/Documentation/Manual/GPUInstancing.html), [mesh collider](https://docs.unity.com/en-us/engine/current/manual/physics-section/physics-overview/collision-section/collider-shapes/mesh-colliders/class-mesh-collider), [skin weights](https://docs.unity3d.com/ScriptReference/QualitySettings-skinWeights.html)
- Times, triangle counts and file sizes of the recipes: measured with Marmor. The tables of pixels and megabytes: arithmetic as given
