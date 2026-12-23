---
name: marmor
description: Create, modify, inspect, render, and export watertight 3D polyhedral models in milliseconds using Marmor (a 9–15 MB native / ~5.9 MB WASM pure-Rust headless 3D modeling engine). Use whenever a task involves 3D mesh/CAD generation, mechanical parts, gears, enclosures, brackets, threads, lofts, pipes, booleans, .glb/faceted .step/.3mf/.stl/.obj/.blend export, textured or weathered PBR materials (painted steel, rust, wood, decals, lettering), texture baking, game-ready assets with LODs and collision for Unity/Unreal/Godot/three.js, 4-view .png studio previews, or dimensioned .svg engineering blueprints.
---

# Marmor — Headless 3D Modeling Skill

Marmor is a lightweight pure-Rust headless 3D modeling engine (9–15 MB native / ~5.9 MB WASM) built for AI agents. It evaluates a compact declarative pipe language (`Marmor-Pipe`) into strict, watertight polyhedral solid geometry, in milliseconds for small parts, with zero GPU required.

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
- `inspect` — Read scene invariants without mutating state, drill into one part (`part: "name"`), run deterministic craftsmanship lint + pairwise contact graph (`lint: true`), or load domain specs (`topic: "bevel"|"deform"|"curves"|"uv"|"remesh"|"scene"|"surface"|"fit"|"edit"|"modifiers"|"topo"|"procedural"|"sculpt"|"attributes"|"materials"|"painting"|"baking"`).
- `tx` — Instant copy-on-write state control: `checkpoint`, `rollback`, `undo`, `reset`.
- `export` — Export to `.glb`, `.step`, `.3mf`, `.stl`, `.obj`, `.svg`, `.png` (studio render), or `.blend` (via local Blender bridge); supports `paths: [...]` batching, `scene: true` multi-part export/render, and `view: "quad|front|back|right|left|top|iso"`.

### Option B — CLI (single-shot Unix pipes)
Use either the compiled native binary (`marmor`) or the cross-platform npm CLI (`npx -y marmor-3d`):
```bash
marmor spec                                       # Print ~1,150-token core language reference
marmor spec --topic deform                        # Load advanced topic: bevel | deform | curves | uv | remesh | scene | surface | fit | edit | modifiers | topo | procedural | sculpt | attributes, materials, painting, baking
marmor spec --gbnf                                # Print GBNF grammar for constrained decoding
marmor lint --json script.marmor                   # Deterministic Layer A lint + contact graph

# Multi-part export/render: ALWAYS pass --scene to include ALL named parts!
# (Omitting --scene exports ONLY the last-modified part.)
marmor eval --strict --critique --scene \
  --out scene.glb \                              # .glb, .blend, .obj, .3mf, .stl, or .step
  --render preview.png \                         # --view quad|front|back|right|left|top|iso
  --draw blueprint.svg <<'EOF'
...Marmor-Pipe script...
EOF
```

---

## 2. Token-Efficient Modeling Workflow

Minimize round-trips and output tokens by treating `Marmor-Pipe` as a parametric script rather than stepping one primitive per turn:

1. **Batch the whole part or assembly into 1–2 `eval` calls.** Define shared parameters as scalars (which persist across MCP `eval` calls), reuse geometry with `def name(p1, p2=default) = expr` macros and `[expr for i in range(n)]` comprehensions, and prefix temporary cutters/helpers with `_` (`_tmp = ...`) so they stay local and never pollute `scene.parts` or `scene: true` exports.
2. **Set coordinates (Z-up) and unit upfront.** Numbers default to meters; for mm/in parts, start with `units("mm")` (or `marmor eval --unit mm`) so `.3mf`/`.step` open at the right size (`.glb` scales to metres; `.stl`/`.obj` keep model units). Primitives center at `(0, 0, 0)` unless placed with `at=(x,y,z)` or `z0=Z` (`z0=` overrides Z if both are given).
3. **Skip routine checkpoints.** `eval` with `strict: true` (default) already auto-rolls back on any error or watertightness failure (`WT!=ok`, `NM>0`). Only call `tx(action="checkpoint", tag="...")` before genuinely risky or exploratory edits you may want to discard even if they succeed.
4. **Verify from the returned diff, then preview once.** Check `WT=ok NM=0`, `bbox`/`size`, `vol`, `genus`, and geometric queries (`clearance(a, b)`, `section(part, z)`) directly in the `eval` output. Preview the full assembly with `export({ path: "preview.png", scene: true })` (MCP) or `marmor eval --scene --render preview.png ...` (CLI) — **never boolean-merge (`add`) separate scene parts just to export or preview them together**; `--scene` / `scene: true` exports all named parts with their materials intact.
5. **Clean up & export.** Remove unwanted parts with `del("name")`, then export with `--scene` (CLI) or `scene: true` (MCP) for multi-part assemblies (`.glb`, `.blend`, `.obj`, `.3mf`, `.stl`, `.step`, `.png`, `.svg`). Without `--scene` / `scene: true`, only the last-modified part exports.

---

## 3. Marmor-Pipe Language Reference

- **Syntax:** `name = expr | op | op` (multi-line `|` supported).
- **Parametric helpers:**
  - Persistent scalars across MCP `eval` calls (`m = 2.0`, `h = 8.0`; rolled back by `tx`).
  - Macros: `def name(p1, p2=default) = expr`; with a part as first parameter also as `part | name(p2)`
  - List comprehensions: `[expr for i in range(n)]` (`range(stop)`, `range(start, stop)`, `range(start, stop, step)`).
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
    - For a used, realistic look, paint and bake instead of guessing scalar values: see section 4.
  - `del("name")` — remove a named part from the scene.
  - `section(part, z)` — returns 2D cross-section loop count & area at plane `Z`.
  - `clearance(a, b)` — returns exact minimum 3D distance between parts `a` and `b`.
- **Advanced Topics (load via `marmor spec --topic <name>` or MCP `inspect({ topic })`):**
  - `deform`: `solidify(t=0.01)` (Blender Simple; `solidify(t, mitre=true)` = mitred shell), `deform("bend"|"twist"|"taper"|"curve"|"lattice", ...)`, `shrinkwrap`/`conform`/`weld` details
  - `curves`: `bezier([...])`, `nurbs([...])`, `nurbs_surface([[...],...], degree=, segs=, weights=, closed=)` (NURBS patch grid; thicken with `sheet(grid, t=)`), `sweep(profile2d, path3d, scale_end=, twist=)`
  - `uv`: `smooth()` (Shade Smooth; parts start auto smoothed at 30) / `smooth(angle=30)`, `flat()`, `unwrap()`, `decimate(ratio=)`
  - `remesh`: `remesh(voxel_size=)`, `bisect(normal=, offset=)`, `knife(normal=, offset=)`, `imprint(outline|part, dir=, tag=)`, `limited_dissolve(angle=)`, `dissolve(sel)`
  - `scene`: multi-part `--scene` / `scene: true` exports across `.glb`, `.blend`, `.obj`, `.3mf`, `.stl`, `.step`, `.png`, `.svg`
  - also `bevel` (bevel, fillet, extrude, inset), `surface` (open surfaces), `fit` (reference fit), `edit` (selections, transform, merge), `modifiers` (Generate modifiers), `topo` (loop tools), `procedural` (scatter, SDF), `attributes` (data layers, vertex groups), `materials` (image textures), `painting` (smart materials, weathering, decals), `baking` (textures, high to low, LODs, engine files)

---

## 4. Paint, Bake, and Ship Game Assets

No Blender, GPU, UV work or downloaded textures needed. The order is always **model → paint → bake last**.

| Step | Use |
|---|---|
| Base look | `smart_mat("painted_steel", color="#B5472A", wear=0.35, rust=0.2, dirt=0.4, seed=1)`. Names: painted_steel, brushed_aluminium, galvanized_steel, rusted_iron, blackened_steel, oxidized_copper, worn_brass, chrome, granite, sandstone, concrete, brick, mossy_rock, cracked_stone, copper_ore, weathered_wood, rubber, hard_plastic, soft_plastic, leather, fabric, glass, ceramic, carbon_fiber |
| Weathering on any material | `edge_wear(0.4)`, `dirt(0.4)`, `dust(0.3)`, `rust(0.3)`, `rust(source="tag:bolts", amount=0.6)` (runs down from bolts), `scratches(20)` |
| Own layers | `paint("#224488", pattern="stripes", scale=0.2, mask="not up", faces="tag:panel")` |
| Signs and lettering | `decal("hazard_stripes", face="front", position=(0,-0.4), size=(0.7,0.12))`, `text_decal("FUEL-09", size=0.12, position=(0,0.3))`, `serial("IND-0842")` |
| Textures | `bake(resolution=2048)` as the **last statement**: the whole scene in one material and texture set |
| Game asset | `game_ready(target_tris=8000, texture_size=2048, lods=[1.0,0.5,0.2], name="crate")` **instead of** `bake()`: LODs, collision shape and a report |
| Engine files | add `out/unity.textures` (or `unreal`, `godot`, `three`, `separate`) to `out` / `--out`; `.glb` embeds the textures anyway |

```marmor
body = box(1, 0.6, 1.4) | bevel(all, 0.04, 2)
  | smart_mat("painted_steel", color="#B5472A", wear=0.35, dirt=0.4)
  | text_decal("FUEL-09", size=0.12, position=(0, 0.3), color="#eeeeee")
  | decal("hazard_stripes", position=(0, -0.5), size=(0.7, 0.12), wear=0.3)
cap = cyl(0.15, 0.15) | bevel(all, 0.02, 2) | on(body) | smart_mat("rubber")
bake(resolution=1024)
```
```bash
marmor eval --strict --scene --out can.glb --out out/unity.textures --render can.png --view iso can.marmor
```

- **Unbaked paint is invisible:** previews and exports show plain colours until `bake()` or `game_ready()`; the log says `paint on ... is not baked yet`.
- **Bevel hard edges before painting.** Wear and highlights need a face to sit on.
- **Keep strengths between 0.2 and 0.5.** Above that everything looks like scrap.
- **Joining drops paint:** `add(b)` gives `b` the target's material and paint. Keep parts separate, or use `add(b, material_mode="transfer")`.
- **Round parts:** leave out `face` and place a decal at a point on the surface, `position=(x,y,z)`; use `mapping="cylindrical"` for patterns.
- **Iterate small:** bake at 512 while judging the look, then once at full size. A 512 bake takes under a second, 1024 about two, a large scene at 2048 around ten.
- **High to low:** `low = box(...) | bake(from=high, resolution=2048)`, then `del("high")`.
- **Judge it** in a single large view (`view: "iso"`, `size: 1024`); the four-view preview is too small for texture detail.
- **Small screens, gauges and labels:** in a big scene they get too few texels to read. Give them more: `bake(4096, focus=["screen", "label"], focus_scale=4)`. `game_ready` takes the same two arguments.
- **Lettering cut off:** a warning says when a `text_decal` is wider than its face; make `size=` smaller.
- **Razor-sharp print on a big part:** a decal is only as sharp as the texture. For key labels, dials and icons use thin geometry instead: `text3d("PLAY", 8, 0.12, font="font.ttf", align="center")` or `extrude2d`, joined with a 0.03 mm gap in front of the surface. Fusing font outlines with `add` can fail; the gap cannot be seen.
- **Many marks on one part:** paint can be added in at most 8 different positions of a part. For ten digits round a counter drum, keep the drum still and give each `text_decal` its own point (and `rotation=180` on the back half) instead of turning the drum between them.
- **Paint chips that look real:** two `paint(stroke=...)` layers along the same zigzag path that fills a ragged triangle: a dark one first, then a slightly thinner light grey one. `falloff` is a number: about 0.1 for a hard edge, 1 for soft rust. Hang chips from an edge; a few sharp ones beat an even haze of `edge_wear`.
- **Glass:** see-through parts keep their own material and cast no occlusion, so what is inside a flask stays bright. Model the liquid as its own part, slightly smaller than the glass.
- **Reuse a finish:** `def steel(p, r=0.3) = p | smart_mat("painted_steel", rust=r)`, then `leg = box(...) | steel(0.5)`. One macro per finish keeps a large scene consistent.
- **Layers close together** (paint on panels over a shell, a cabin inside a body): give `game_ready` a short search distance, `cage=0.004`, or a surface picks up the colour of the one behind it. `ao_distance=0.25` keeps the inside of a car from going black.
- The npm / WASM package has all of this too, with textures up to 2048 px. It bakes the same pixels on one core, roughly ten times slower than the native binary, so judge the look at 256 or 512. Texture folders such as `out/unity.textures` need the native binary.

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

### Things That Move: Vehicles, Doors, Machines

Give every part that moves a `joint` before `game_ready()`. It then stays its own node, with its origin on the pivot, in a real parent/child tree. Everything without a joint is merged into one `car_LOD0`.

```marmor
units("m")
body = box(1.6, 3.8, 0.5) | move(0, 0, 0.6)
  | cut(cyl(0.40, 0.5) | rotate(0, 90, 0), at=[(0.8,-1.2,0.32), (-0.8,-1.2,0.32), (0.8,1.2,0.32), (-0.8,1.2,0.32)])
  | bevel(all, 0.02, 2) | smart_mat("painted_steel", color="#B5472A", wear=0.15)
def hub(x, y) = cyl(0.06, 0.08) | rotate(0, 90, 0) | move(x * 0.6, y, 0.32) | smart_mat("blackened_steel")
def tyre(x, y) = cyl(0.32, 0.2) | bevel(all, 0.03, 3) | rotate(0, 90, 0) | move(x * 0.75, y, 0.32) | smart_mat("rubber")
upright_L = hub(1, -1.2) | joint("body", "prismatic", axis="z", limits=(-0.08, 0.06), pivot=(0.6, -1.2, 0.32))
knuckle_L = box(0.04, 0.1, 0.1) | move(0.53, -1.2, 0.32) | smart_mat("blackened_steel")
  | joint("upright_L", "revolute", axis="z", limits=(-35, 35), pivot=(0.6, -1.2, 0.32))
wheel_FL = tyre(1, -1.2) | joint("knuckle_L", "revolute", axis="x", pivot=(0.75, -1.2, 0.32))
wheel_RL = tyre(1, 1.2) | joint("body", "revolute", axis="x", pivot=(0.75, 1.2, 0.32))
game_ready(target_tris=6000, texture_size=512, name="car")
```

- **Axes:** metres, front facing **-Y**, up +Z, ground at z=0, origin between the axles. In the `.glb` that is +Z forward and +Y up, and the car's left is +X.
- **One motion per joint.** A front wheel needs three: body → upright (`prismatic` z, suspension) → knuckle (`revolute` z, steering) → wheel (`revolute` x, rolling). Put the pivot of the wheel at its exact centre.
- **Hinges** sit on the panel's edge, slightly outside the skin. Doors turn about z, bonnet, boot and pedals about x. A pivot inside the panel drives its edge into the body.
- **Follow-on parts:** glass, handles and mirrors go on the door with `joint("door_L", "fixed")`. Do the same for lights that the game switches on, or they are merged into the body.
- **Model everything closed and straight.** Limits are measured from there: degrees for `revolute`, model units for `prismatic`. They are written to `extras.marmor_joint`; the engine does not enforce them until your import script reads them.
- **Cut panels from one skin.** Build the whole body surface once and cut doors, bonnet and boot out of it, so the gaps are even.
- **Check the whole travel, not only the rest pose:** steer to both locks at full bump and droop, open each door in steps, and look for parts running into each other.
- **Building the parts:** `join(b, c)` keeps separate shells and their own materials but refuses overlaps; `add(b, material_mode="transfer")` fuses overlapping pieces and keeps the paint.
- **Dozens of small parts on one body:** unite the small parts with each other first, in groups of about seven, then add that one result to the body. Adding them to the body one by one recomputes the whole body every time (over two minutes instead of eight seconds on a 60,000-triangle radio).
- **Fits between parts:** leave 0.3 mm or more round pins, drums and sockets, and test the rest pose for overlaps too, not only the travel.
- **Cut each piece before you paint and join it.** A cut made after joining shows the first piece's colour inside every hole.
- **A sliding part needs room behind and in front of it:** hollow it out by the full travel, and give parts that press in a pocket.
- **Crisp flat faces beside small bevels:** end the part with `average_normals(mode="face_area")`. Without it, wide chamfers look soft and rounded.
- **Left and right copies:** `mirror(x)` joins the copy to the original when the part touches or crosses the centre plane. For a separate right-hand part use `scale(-1, 1, 1)`.
- **Suspension arms and dampers swing with the wheel:** give each its own `revolute` joint at its inner mount. Then test steering lock and full bump together: that is where a tyre meets the bumper.
- **Off-road tyres:** cut or add the tread blocks one ring at a time, with a gap between rings. Blocks that touch each other make the tyre non-manifold.
- **Many tiny parts need a big texture:** thousands of blocks and bolts are thousands of UV islands. If `game_ready` says they do not fit, use `texture_size=2048` or more even for a draft.
- **Read the first word of the last report:** `ERR` with `WT=BAD` or `NM=1` on the finished asset means two surfaces share an edge, often a section line a few millimetres from a cut. The file is still written unless you use `--strict`, so look before you hand it over.
- **Panels a game can open or hide:** join all skin panels into one part, `add(..., material_mode="transfer")`, and give it a `fixed` joint to the frame. The body can then come off as one piece and leave the chassis. Hang the bonnet and lights on that part.
- **Bonnet or boot from one skin:** hollow the body with the same sections pulled 3 cm inwards, then `intersect` the skin with the outline for the panel and `cut` a slightly larger outline from the body. Put the hinge on the **top** rear edge; at the underside the panel swings back into the body.
- **Joining says "surfaces meet almost tangentially":** two faces lie nearly on the same plane. Move one of them about a centimetre, so they clearly overlap or clearly miss.
- **What you get:** one root node `car` holding the LODs, the collision shape, glass and moving parts. The collision shape covers only what stands still, so give wheels and doors colliders in the engine.
- **Levels of moving parts:** in the `.glb`, `wheel_FL` is an empty node on the pivot that holds `wheel_FL_LOD0`, `wheel_FL_LOD1`, .... Turn `wheel_FL`; to change level, show every node ending in the same `_LODn` across the whole car and hide the rest. Glass has one level and always shows. In the script the full level is just `wheel_FL`.
- **Budget:** `target_tris` covers body and moving parts together, at every level. If the lowest level looks broken, raise its share (`lods=[1.0, 0.5, 0.3]`) or leave out tiny moving parts' joints, since every joint costs one draw call at every level.

---

### Buildings You Can Walk Into

- **Collision:** use `collision="convex_parts"` and keep every wall, floor, deck, railing and stair as its own named part. Each part becomes one convex hull, so a part with a hole in it (a door frame, a wall panel, an L-shaped panel) closes the doorway with an invisible wall.
- **Split a finished part around its opening:** paint it once as `_whole`, then `left = _whole | intersect(box(...) | move(...))` and the same for right, top, bottom and any corner pieces. The cuts do not show and the paint carries over. Count the cells: chamfered corners inside the opening are easy to lose.
- **Test it:** cast rays through every doorway, along every walkway and down onto the stairs against `<name>_collision` in the exported file. A render never shows this fault.
- **Stairs:** stringers and treads in one part give a ramp-shaped hull that a character can walk up. Keep the handrails as separate straight runs. Most character controllers stop at 45 degrees.
- **Sliding doors:** leave room for the handles, bolts and trim, not only for the panel, and check what the open leaf covers.
- **Hinged doors in a deep frame:** put the pivot at the outer face of the frame, or the leaf cuts into the jamb. Test the direction: a negative angle may be the one that opens outwards.
- **Cranes and hoists:** nest bridge, trolley and hook as three sliding joints, and set the limits by testing the corners of the travel together, not one axis at a time.
- **Many small parts:** a script may make 2,048 macro calls. Unite the pieces that share a paint first and apply the paint macro once; it also builds several times faster.
- **Lower levels** break thin railings and ladders. Use `LOD0` while the player is inside.

## 5. Verified Recipes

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

### Fit a Model to a Reference Drawing (Measured Camera + Reference Fit)
When matching a turnaround sheet or blueprint, register each drawn view in a calibration JSON (`marmor spec --topic fit`) and let Marmor measure the silhouette instead of eyeballing renders:
```json
{"image": "sheet.jpg", "tol_px": 2,
 "views": [{"name": "side", "crop": [720,120,1280,390], "view": "back", "origin_px": [1035,380], "px_per_unit": 4.66,
            "outline": [[-40,0],[40,0],[40,25],[-40,25]]}]}
```
```bash
marmor fit --ref ref.json model.marmor --out fit.png --tol 2 --json   # exit 4 = outside tolerance
marmor render model.marmor --out side.png --view back --origin-px 315,260 --scale 4.66 --size 560x270 --mode mask --transparent
```
MCP: `inspect(fit="ref.json", tol=2, out="fit.png")`; measured PNGs via `eval`/`export` `camera={view, center|origin_px, scale, size, mode, background}`. Each view reports IoU, Hausdorff/mean contour distance (px and model units), PASS/FAIL against the ±tol band and ranked worst runs with model coordinates; the overlay shows red = model outside, blue = model inside, green = band. Mark inconsistent views `"informational": true`.

---

## 6. Troubleshooting & Best Practices

- **Through-cuts:** Always make cutting cylinders/boxes taller than the target solid (e.g., cut a `0.4`-thick plate with a `1.0`-tall cylinder) to avoid grazing coplanar ambiguity.
- **Overlapping joins:** When joining two solids with `add()` (like a bolt head + thread or mug body + handle), overlap them slightly (`0.02` units) rather than kissing at an exact zero-thickness plane.
- **Bevel order:** Apply `bevel(vertical, w)` *before* `shell(t)` when hollowing an enclosure so inner and outer walls stay clean and uniform.
- **Batch multi-hole cuts:** Pass a coordinate list (or comprehension `[... for i in range(n)]`) to `cut(cyl(r, h), at=...)` instead of chaining separate `cut()` calls — it is faster and produces cleaner topology.
- **Keep scenes clean:** Prefix intermediate meshes with `_` (`_cut`, `_body`) so only final parts enter `scene.parts`, or remove stale parts with `del("name")`.
- **3D-print readiness:** Decide `render-only` vs. `print` upfront—for printable parts, start with `units("mm")`, use higher segment counts (`segs=64`) on measured bores/cylinders, and model functional mating faces/holes before aesthetic bevels.
- **Strict verification:** Never deliver a mesh that fails `--strict` (`WT=ok NM=0`). `eval(strict=true)` auto-rolls back failures cleanly; use `tx(action="undo")` if a valid edit needs reverting.
