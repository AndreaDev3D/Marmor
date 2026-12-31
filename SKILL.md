---
name: marmor
description: Create, inspect, render and export watertight 3D models from short scripts with Marmor, a headless 3D engine. Use when a task involves 3D models or CAD - mechanical parts, gears, enclosures, props, vehicles, buildings, trees, plants, rocks, creatures, booleans, lofts, pipes, threads, textured or weathered PBR materials, texture baking, UV unwrapping, topology, game-ready assets with LODs and collision for Unity, Unreal, Godot or three.js - or needs .glb, .step, .3mf, .stl, .obj or .blend files, .png previews, wireframe pictures or dimensioned .svg blueprints. This is the core - the interface, the language and an index of the 19 topic skills (modeling, hard surface, vehicles, weapons, characters, organic, materials, rendering, animation, engines, budgets and more).
---

# Marmor: Headless 3D Modeling

Marmor is a pure-Rust 3D modeling engine for AI agents (13–19 MB native, ~6.8 MB WASM). It turns a compact script language (`Marmor-Pipe`) into strict, watertight geometry, in milliseconds for small parts, without a GPU or Blender.

This file is the core: how to run it, the language, and the rules for every model. **Load the topic skill for the task before you start**; each one holds tested recipes and the mistakes that cost the most time.

| The task | Skill |
|---|---|
| A machine part, device, housing, furniture; a boolean fails; a script is slow | `marmor-modeling` |
| Bevels, panel lines, vents, screws, sci-fi surfaces; smudged shading | `marmor-hard-surface` |
| Car, truck, motorbike, tank, aircraft | `marmor-vehicles` |
| Weapon, tool, lamp, anything held in the hand | `marmor-weapons-props` |
| Person, robot, clothes, hands, skeletons | `marmor-characters` |
| A face that talks, blinks or shows feelings; blend shapes, visemes, lip sync | `marmor-faces` |
| Hair, fringe, mane | `marmor-hair` |
| Eyebrows, lashes, stubble, moustache, beard | `marmor-facial-hair` |
| **Anything that grew or eroded:** trunks and bark from close by, fruit, bones for a creature, skeletons, rocks, ore; a shape looks too smooth or regular; the user asks to sculpt | `marmor-organic`: follow its steps in order |
| Animals, monsters, fish, insects: fur, horns, hoofs, fins, tails, eyelids, a mouth that opens | `marmor-animals`, then `marmor-organic` for the sculpting |
| Wings, tails and crests with feathers | `marmor-feathers` |
| Plants with leaves: trees, bushes, flowers, grass, ferns, vines, moss, corals, mushrooms; a land full of them, with a far picture and wind | `marmor-plants` |
| The user gave a picture, turnaround sheet or blueprint | `marmor-reference` |
| Good topology, quads, retopology, low poly, subdivision, bending parts | `marmor-topology` |
| The user gave a texture, label or logo; unwrapping; stretched or mirrored pictures | `marmor-uv` |
| Realistic paint, rust, wear, lettering, decals, baking | `marmor-texturing` |
| Which material, PBR values, glass, car paint, cloth, "looks like plastic" | `marmor-materials` |
| A beautiful picture, light, camera, turntable, portfolio | `marmor-rendering` |
| It has to move: doors, machines, walk cycles, idles, a GIF of it working | `marmor-animation` |
| Buildings, halls, streets, terrain, trim sheets; big surfaces look blurred up close | `marmor-environments` |
| Wall, floor, stair and pipe pieces that snap together | `marmor-modular-kits` |
| Game-ready export, LODs, collision, moving parts | `marmor-game-assets` |
| Import into Unity, Unreal, Godot, three.js or Roblox; wrong axis or size | `marmor-engines` |
| How many triangles, how large a texture; frame rate, phones, headsets | `marmor-performance` |
| Film, still pictures, subdivision, UDIM tiles | `marmor-film-assets` |

If a skill is not installed, print it: `marmor skills uv` or `npx -y marmor-3d skills uv`. `marmor skills --install` puts all of them where the agent looks for skills. Most assets need two or three: a car from a drawing is `reference`, `modeling`, `texturing` and `game-assets`; a tree in a metal planter is `reference`, `organic` for the tree, `modeling` for the planter, and `game-assets`.

## 1. Choose Your Interface

### Option A — MCP Server (preferred for iterative modeling)
Connect `marmor-mcp` (native binary) or `npx -y -p marmor-3d marmor-3d-mcp` (zero-install WASM via npm):
```json
{
  "mcpServers": {
    "marmor": {
      "command": "npx",
      "args": ["-y", "-p", "marmor-3d", "marmor-3d-mcp"]
    }
  }
}
```
Exposed tools (4 tools, ~1,700 `o200k` tokens total, Native = WASM parity; optional `--log <path>` JSONL session journal):
- `eval` — Run transactional `Marmor-Pipe` code (`strict: true` auto-rolls back any non-manifold result) and return a delta-first spatial diff (`WT`, `NM`, `g`, `vol`, `bbox`, `size`, tags; collapses unchanged healthy parts on >2-part edits and reports `sync:` staleness when prior renders/exports are outdated). Pass `out: ["preview.png", "scene.glb"]` (plus `scene`, `size`, `view`) to build, render, and export in **1 turn**.
- `inspect` — Read scene invariants without mutating state, drill into one part (`part: "name"`), run deterministic craftsmanship lint + pairwise contact graph (`lint: true`), or load domain specs (`topic: "bevel"|"deform"|"curves"|"uv"|"remesh"|"scene"|"surface"|"fit"|"edit"|"modifiers"|"topo"|"procedural"|"sculpt"|"attributes"|"materials"|"painting"|"baking"|"tiling"|"materials_list"`).
- `tx` — Instant copy-on-write state control: `checkpoint`, `rollback`, `undo`, `reset`.
- `export` — Export to `.glb`, `.gltf` (images as files; native only), `.usdz`, `.usda`, `.step`, `.3mf`, `.stl`, `.obj`, `.svg`, `.png` (studio render), `.gif` (a turn of the model, or a clip playing), or `.blend` (via local Blender bridge); supports `paths: [...]` batching, `scene: true` multi-part export/render, and `view: "quad|front|back|right|left|top|iso"`, with `+wire` for the mesh over the picture (`"iso+wire"`), `+tris`, `+clay`, `+density` or `+photo` (a photograph with real light, reflections and glass, in seconds), and `camera: {eye, look, fov, size}` for a first-person picture.

### Option B — CLI (single-shot Unix pipes)
Use either the compiled native binary (`marmor`) or the cross-platform npm CLI (`npx -y marmor-3d`):
```bash
marmor spec                                       # Print ~1,150-token core language reference
marmor spec --topic deform                        # Load advanced topic: bevel | deform | curves | uv | remesh | scene | surface | fit | edit | modifiers | topo | procedural | sculpt | attributes, materials, painting, baking, tiling, materials_list
marmor spec --gbnf                                # Print GBNF grammar for constrained decoding
marmor lint --json script.marmor                   # Deterministic Layer A lint + contact graph
marmor render script.marmor --scene --view iso+photo --size 1000 --out photo.png   # A photograph; bake() the paint first
marmor eval --draft --scene --render p.png script.marmor   # Trial run: baked textures at most 512 px, seconds instead of minutes
marmor eval --timings --scene script.marmor        # Slow script? The slowest lines and operations
marmor skills                                     # List the topic skills; `marmor skills uv` prints one, `--install` copies all

# Multi-part export/render: ALWAYS pass --scene to include ALL named parts!
# (Omitting --scene exports ONLY the last-modified part.)
marmor eval --strict --critique --scene \
  --out scene.glb \                              # .glb, .blend, .obj, .3mf, .stl, or .step
  --render preview.png \                         # --view quad|front|back|right|left|top|iso, or iso+wire for the mesh on top
  --draw blueprint.svg <<'EOF'
...Marmor-Pipe script...
EOF
```

## 2. Token-Efficient Modeling Workflow

Minimize round-trips and output tokens by treating `Marmor-Pipe` as a parametric script rather than stepping one primitive per turn:

1. **Batch the whole part or assembly into 1–2 `eval` calls.** Define shared parameters as scalars (which persist across MCP `eval` calls), reuse geometry with `def name(p1, p2=default) = expr` macros and `[expr for i in range(n)]` comprehensions, and prefix temporary cutters/helpers with `_` (`_tmp = ...`) so they stay local and never pollute `scene.parts` or `scene: true` exports.
2. **Set coordinates (Z-up) and unit upfront.** Numbers default to meters; for mm/in parts, start with `units("mm")` (or `marmor eval --unit mm`) so `.3mf`/`.step` open at the right size (`.glb` scales to metres; `.stl`/`.obj` keep model units). Primitives center at `(0, 0, 0)` unless placed with `at=(x,y,z)` or `z0=Z` (`z0=` overrides Z if both are given).
3. **Skip routine checkpoints.** `eval` with `strict: true` (default) already auto-rolls back on any error or watertightness failure (`WT!=ok`, `NM>0`). Only call `tx(action="checkpoint", tag="...")` before genuinely risky or exploratory edits you may want to discard even if they succeed.
4. **Verify from the returned diff, then preview once.** Check `WT=ok NM=0`, `bbox`/`size`, `vol`, `genus`, and geometric queries (`clearance(a, b)`, `section(part, z)`) directly in the `eval` output. Preview the full assembly with `export({ path: "preview.png", scene: true })` (MCP) or `marmor eval --scene --render preview.png ...` (CLI) — **never boolean-merge (`add`) separate scene parts just to export or preview them together**; `--scene` / `scene: true` exports all named parts with their materials intact.
5. **Clean up & export.** Remove unwanted parts with `del("name")`, then export with `--scene` (CLI) or `scene: true` (MCP) for multi-part assemblies (`.glb`, `.usdz`, `.blend`, `.obj`, `.3mf`, `.stl`, `.step`, `.png`, `.gif`, `.svg`). Without `--scene` / `scene: true`, only the last-modified part exports.

## 3. Marmor-Pipe Language Reference

- **Syntax:** `name = expr | op | op` (multi-line `|` supported).
- **Parametric helpers:**
  - Persistent scalars across MCP `eval` calls (`m = 2.0`, `h = 8.0`; rolled back by `tx`).
  - Macros: `def name(p1, p2=default) = expr`; with a part as first parameter also as `part | name(p2)`
  - Lists as in Python: `[expr for i in range(n)]` (`range(stop)`, `range(start, stop)`, `range(start, stop, step)`), `for x, y in points`, `for i, (x, y) in enumerate(points)`, `for a, b in zip(l, m)`, several `for` in one list, `if i % 2 == 0` at the end, `points[i]`, `points[1:-1]`, `points[::-1]`, `points + [(1, 0)]`.
  - A choice: `0.4 if i % 2 == 0 else 0.6`, also between whole parts and inside `expr="..."`. Comparisons work only after `if`; everywhere else they are selectors and stand in quotes.
  - Local mesh helpers: `_tmp = ...` stays local to the script and is excluded from `scene.parts` and `scene: true` exports.
  - Delete named part: `del("name")`.
- **Math:** `+ - * / sqrt sin cos tan asin acos atan atan2 abs pi`.
- **Common primitive kwargs:** `at=(x,y,z)` or `at=[(x,y,z), ...]` (batch), `z0=Z`, `rot=(rx,ry,rz)`.

### Primitives
| Primitive | Notes |
|---|---|
| `box(sx, sy, sz, at=, z0=)` | Axis-aligned box |
| `cyl(r, h, segs=32, axis=x\|y\|z, at=, z0=)` | Cylinder (`axis=x`, `y`, or `z` unquoted, default `z`; `segs=6` gives hex vertices at `k*60°`) |
| `cone(r0, r1, h)` | Frustum / cone |
| `sphere(r)` | UV sphere |
| `torus(R, r)` | Major radius `R`, tube radius `r` |
| `pipe(ro, ri, h)` | Hollow cylindrical tube |
| `gear(teeth, module=1.0, h=1.0, pressure_angle=20, bore=0)` | Involute spur gear (tooth 0 on `+X`; mesh pair at center distance `m*(z1+z2)/2` with gear 2 rotated `180/z2` deg if `z2` is even, `0` deg if `z2` is odd) |
| `extrude2d([(x,y), ...], z0, z1, holes=)` | Extrude closed 2D polygon with optional inner holes |
| `revolve([(r,z), ...], segs=32)` | Lathe profile around Z (auto-closes at `r=0`) |
| `loft([(z, [(x,y), ...]), ...], segs=, exact=)` | Multi-section loft. Sections with the same point count keep their own points (corners stay sharp, ruled faces); `segs=n` (8..128; warns if clamped), different counts or a wall `t=` resample every section to n points (24 by default) |
| `thread(r0, r1, pitch, turns)` | Watertight helical screw thread |
| `arc_tube(center=(x,y,z), rx=, rz=, start=-90, end=90, r=0.08)` | Curved handle / arc sweep |
| `tube([(x,y,z), ...], r=0.08, cap="flat")` | Polyline pipe sweep; `cap="round"` = hemisphere end centred on the path end (adds `r`), a number = rounded-rim fillet radius (adds that much), `(start, end)` or `cap_start=`/`cap_end=` per end |
| `text3d("TEXT", height=0.3, depth=0.08)` | Watertight 3D extruded vector text |
| `load("path.glb\|obj\|stl")` | Import existing `.glb`, `.obj`, or `.stl` mesh (or uploaded asset key in `marmor-server`) |

### Operations & Selectors
- **Booleans:** `add(b, at=)`, `cut(b, at=)`, `intersect(b)` — `at=[...]` runs fast batch CSG.
  - `weld(b, r, segs=4)` or `add(b, blend=r)` — SDF smooth union (weld a floater into its base; not Blender's Weld modifier, which is `merge_by_distance(d)`): a soft fillet reaching about `r` up the detail and `r` out along the base. Only the blend band is refined (edges ~`r/segs`) and moved, so flat faces and sharp edges elsewhere stay exact; only the visible seam blends (a thin base's underside is left alone). The parts must overlap: sink the floater slightly into the base first (e.g. `conform()` then `move`). Example: `boss = cyl(0.3, 0.5, z0=0.05) | weld(plate, 0.1)`.
- **Features:**
  - `bevel(edges, w, segs=1, profile=0.5)` — semantic selectors: `vertical`, `top_rim`, `bottom_rim`, `outer_rim`, `sharp`, `all` (never guess integer edge indices). Works on curved chains (boolean seams, loft rims) too; options `mode=`, `angle=`, `clamp=`, `affect="vertices"` in `inspect(topic="bevel")`.
  - `shell(t, open_top=true)` — hollow solid with wall thickness `t`.
  - `subsurf(levels=1, crease=false)` — Catmull-Clark subdivision with Blender's limit-surface positions (`crease=true` preserves sharp rims; `limit_surface=false` keeps the cage positions).
  - `extrude(faces, d, mode="normals"|"region"|"individual")` | `inset(faces, amt, depth=0, individual=false, outset=false)` (even on curved regions; `spec --topic bevel`) — face selectors: `top`, `bottom`, `sides`, `all`.
  - `mirror(x|y|z)` | `pattern_linear(n, step=(dx,dy,dz))` / `array(n, step=)` | `pattern_radial(n, r=, axis=z)` / `radial(n, r=, axis=z)` | `decimate(ratio=1, faces=)` (QEM LOD reduction preserving watertightness)
- **Transforms & Relational Placement:**
  - `move(x, y, z)` | `rot(rx, ry, rz)` (degrees) | `scale(sx, sy, sz)`
  - `on(base)` (rests cleanly on top of `base`) | `align(x|y|z, min|center|max, val)` | `align_z0(z)`
  - `conform(part, dir=(0,0,-1), gap=0)` — slide rigidly along `dir` until it touches `part` (exact contact on curved/any shape; backs out of an overlap).
  - `shrinkwrap(part, mode="nearest"|"project"|"nearest_vertex"|"target_project"|"drape", snap=, dir=, offset=0, subdivs=0, falloff=0)` — Blender's Shrinkwrap; fit a floater (boss, badge, bezel) onto `part`'s surface. `subdivs=3` lets a flat base follow a curve; `falloff=d` fades the wrap over height `d` above the part's bottom and lets everything higher ride rigidly, so a boss base hugs while its top stays flat; `mode="drape"` bends a plate onto the surface keeping its thickness. Example: `boss = cyl(0.3, 0.2, z0=1.1) | shrinkwrap(ball, dir="-z", subdivs=3, falloff=0.05)`. Faces between snapped vertices are chords, so on a faceted target the base dips slightly (lint `PART_INTERSECTION`): add a small `offset`, raise the target's `segs`, or `add()` the floater in.
- **Materials, State & Spatial Queries:**
  - `mat("name", color=(r,g,b[,a]), metallic=0.0, roughness=0.5, alpha=1.0, emissive=(r,g,b), emissive_strength=1.0, transmission=0.0, ior=1.5, double_sided=false, faces=)` | `color(r,g,b[,a], alpha=)`
    - Colors are display **sRGB** (`0..1`) and automatically converted to linear RGB in glTF `.glb` export (matching Marmor's PNG preview).
    - Use `alpha=0.25` (or `opacity=0.25` / 4-tuple `color=(1,1,1,0.25)`) for translucent steam/smoke/tinted glass (`alphaMode: "BLEND"` in `.glb`), `transmission=0.85, ior=1.33` for refractive water/glass (`KHR_materials_transmission`), and `emissive=(1.0, 0.78, 0.45), emissive_strength=2.0` for glowing lamps/shoji/screens.
    - Colours also take `"#RRGGBB"`. Images: `mat("steel", color_map="c.png", normal_map="n.png", orm_map="orm.png", uv_scale=2)` (topic `materials`).
    - For a used, realistic look, paint and bake instead of guessing scalar values: see section 5 and the `marmor-texturing` skill.
  - `del("name")` — remove a named part from the scene.
  - `section(part, z)` — returns 2D cross-section loop count & area at plane `Z`.
  - `clearance(a, b)` — returns exact minimum 3D distance between parts `a` and `b`.
- **Advanced Topics (load via `marmor spec --topic <name>` or MCP `inspect({ topic })`):**
  - `deform`: `solidify(t=0.01)` (Blender Simple; `solidify(t, mitre=true)` = mitred shell), `deform("bend"|"twist"|"taper"|"curve"|"lattice", ...)`, `shrinkwrap`/`conform`/`weld` details
  - `curves`: `bezier([...])`, `nurbs([...])`, `nurbs_surface([[...],...], degree=, segs=, weights=, closed=)` (NURBS patch grid; thicken with `sheet(grid, t=)`), `sweep(profile2d, path3d, scale_end=, twist=)`
  - `uv`: `smooth()` (Shade Smooth; parts start auto smoothed at 30) / `smooth(angle=30)`, `flat()`, `unwrap()`, `decimate(ratio=)`
  - `remesh`: `remesh(voxel_size=)`, `bisect(normal=, offset=)`, `knife(normal=, offset=)`, `imprint(outline|part, dir=, tag=)`, `limited_dissolve(angle=)`, `dissolve(sel)`
  - `scene`: multi-part `--scene` / `scene: true` exports across `.glb`, `.blend`, `.obj`, `.3mf`, `.stl`, `.step`, `.png`, `.svg`
  - also `bevel` (bevel, fillet, extrude, inset), `surface` (open surfaces), `fit` (reference fit), `edit` (selections, transform, merge), `modifiers` (Generate modifiers), `topo` (loop tools), `procedural` (scatter, SDF), `attributes` (data layers, vertex groups), `materials` (image textures), `painting` (smart materials, weathering, decals), `baking` (textures, high to low, LODs, engine files), `tiling` (repeating textures, trim sheets, pixels per metre, a supplied texture on exact faces)

## 4. Rules for Every Model

1. **Order:** model, then paint, then `bake()` or `game_ready()` as the **last** statement.
2. **Real size.** `units("m")` for vehicles and buildings, `units("mm")` for devices and printed parts. Front faces **-Y**, up is +Z, the ground is z = 0.
3. **Round the edges.** A small `bevel` on every hard edge gives light and wear something to sit on.
4. **Look before you hand over:** one large picture (`--view iso --size 1024`), one of the back, and `--view iso+wire` for the mesh. Numbers prove it is closed, not that it looks right.
5. **How close will people get?** A texture looks sharp from `935 / (pixels per metre)` metres. `texel_density()` prints the value per part, `--view iso+density` colours it: green is sharp, red is blurred.

### Where to Save the Files

Put everything about one asset in `output/<asset-name>/` inside the person's project, from the first build on. Never leave the model or its pictures in a temp folder: the person can't find them there.

```text
output/rally-coupe/
  rally-coupe.marmor   the script, so the model can be changed and rebuilt
  rally-coupe.glb      the finished model
  preview.png          one large view
  renders/             other views: rear.png, open.png, cabin.png
  reference/           the pictures the person gave you: exterior.jpg, interior.jpg
  PIVOTS.md            only if parts move: part, parent, axis, range, pivot
```
```bash
marmor eval --strict --scene --out output/crate/crate.glb --render output/crate/preview.png --view iso output/crate/crate.marmor
```

- Copy reference pictures in first, unchanged and named after what they show, so the model can always be compared with them.
- Overwrite the same files on each new version, so the folder always shows the current state. Trial builds and scratch scripts can go to a temp folder.
- Don't overwrite a folder you didn't make: pick another name, such as `canister-weathered` beside `canister`.
- When you show or mention a picture, give its path in this folder, and end by naming the folder.

## 5. Paint, Bake and Ship

No UV work or downloaded textures are needed: paint works in 3D and the bake makes the UVs. A fuel can from start to finish:

```marmor
body = box(1, 0.6, 1.4) | bevel(all, 0.04, 2)
  | smart_mat("painted_steel", color="#B5472A", wear=0.35, dirt=0.4)
  | text_decal("FUEL-09", size=0.12, position=(0, 0.3), color="#eeeeee")
  | decal("hazard_stripes", position=(0, -0.5), size=(0.7, 0.12), wear=0.3)
cap = cyl(0.15, 0.15) | bevel(all, 0.02, 2) | on(body) | smart_mat("rubber")
bake(resolution=1024)
```
```bash
marmor eval --strict --scene --out can.glb --render can.png --view iso can.marmor
```

- **Unbaked paint is invisible:** previews and exports show plain colours until the bake; the log says `paint on ... is not baked yet`.
- **For a game** end with `game_ready(target_tris=8000, texture_size=2048, name="can")` instead of `bake()`: it adds LODs, a collision shape and a report, and keeps parts with a `joint` separate on their pivots.
- **Large surfaces** (walls, floors, hulls) need repeating textures instead of one bake: `tile_sheet`, `trim_sheet`, `uv_tile` and `uv_trim`.
- **The user's own texture:** `mat("label", color_map="label.png", shared=true) | uv_fit("front")` puts it on a face at its full sharpness.
- **Engine texture files:** add `out/unity.textures` (or `unreal`, `godot`, `three`) to `--out`; the `.glb` has the textures inside anyway.
- **The npm / WASM package** does all of this on one core, roughly ten times slower, with textures up to 2048 px and without texture folders. Judge the look at 256 or 512 there.

## 6. Verified Recipes

### Meshing Spur Gears (Single-Call Parametric Assembly)
```marmor
units("mm")
m = 2.0
z1 = 12
z2 = 24
h = 8.0
cd = m * (z1 + z2) / 2

def ring(n, r, z=0) = [(r * cos(2 * pi * i / n), r * sin(2 * pi * i / n), z) for i in range(n)]

_hole = cyl(2.5, h + 4)
pinion = gear(z1, module=m, h=h, bore=3, z0=0)
  | mat("steel", color=(0.62, 0.68, 0.76), metallic=0.9, roughness=0.25)
wheel = gear(z2, module=m, h=h, bore=4, z0=0)
  | cut(_hole, at=ring(6, 13, h / 2))
  | rot(0, 0, 180 / z2)
  | move(cd, 0, 0)
  | mat("brass", color=(0.82, 0.66, 0.28), metallic=0.88, roughness=0.28)
```
Then render/export both gears together in one call — MCP: `export({ paths: ["gears.png", "gears.glb"], scene: true })`, or CLI: `marmor eval --scene --out gears.glb --render gears.png gears.marmor`. `_hole` stays local and does not appear in the exported scene.

### Brushed-Steel 5-Hole Mounting Flange
```marmor
flange = box(4, 2, 0.4)
  | mat("brushed_steel", color=(0.55, 0.68, 0.85), metallic=0.9, roughness=0.25)
  | cut(cyl(0.5, 1.0))
  | cut(cyl(0.25, 1.0), at=[(-1.4,-0.5,0), (-1.4,0.5,0), (1.4,-0.5,0), (1.4,0.5,0)])
section(flange, 0.0)
```

### Beveled Hollow Enclosure
```marmor
enclosure = box(3.0, 2.0, 1.0, z0=0)
  | bevel(vertical, 0.2, segs=3)
  | shell(0.15, open_top=true)
  | mat("anodized_teal", color=(0.18, 0.56, 0.60), metallic=0.7, roughness=0.35)
```

### Helical Threaded Hex Bolt
```marmor
_head = cyl(0.7, 0.4, segs=6, z0=0)
_shank = thread(0.32, 0.42, 0.16, 6) | align_z0(0.38)
bolt = _head | add(_shank)
  | mat("titanium", color=(0.74, 0.78, 0.84), metallic=0.92, roughness=0.22)
```

### Ceramic Mug (Shell + Arc Handle)
```marmor
_body = cyl(0.5, 1.0, segs=32, z0=0) | shell(0.08, open_top=true)
_handle = arc_tube(center=(0.48, 0, 0.5), rx=0.26, rz=0.28, start=-85, end=85, r=0.065)
mug = _body | add(_handle)
  | mat("terracotta", color=(0.72, 0.36, 0.24), metallic=0.0, roughness=0.72)
```

## 7. Troubleshooting & Best Practices

- **Through-cuts:** Always make cutting cylinders/boxes taller than the target solid (e.g., cut a `0.4`-thick plate with a `1.0`-tall cylinder) to avoid grazing coplanar ambiguity.
- **Joins:** `add()` joins faces that lie flush on each other, and closes gaps the size of a rounding error. Round parts (a handle on a mug) must reach into each other a little, and parts that meet only along an edge or at a corner are refused. Join many at once: `add([a, b, c])`.
- **Bevel order:** Apply `bevel(vertical, w)` *before* `shell(t)` when hollowing an enclosure so inner and outer walls stay clean and uniform.
- **Batch multi-hole cuts:** Pass a coordinate list (or comprehension `[... for i in range(n)]`) to `cut(cyl(r, h), at=...)` instead of chaining separate `cut()` calls — it is faster and produces cleaner topology.
- **Keep scenes clean:** Prefix intermediate meshes with `_` (`_cut`, `_body`) so only final parts enter `scene.parts`, or remove stale parts with `del("name")`.
- **3D-print readiness:** Decide `render-only` vs. `print` upfront—for printable parts, start with `units("mm")`, use higher segment counts (`segs=64`) on measured bores/cylinders, and model functional mating faces/holes before aesthetic bevels.
- **Strict verification:** Never deliver a mesh that fails `--strict` (`WT=ok NM=0`). `eval(strict=true)` auto-rolls back failures cleanly; use `tx(action="undo")` if a valid edit needs reverting.
