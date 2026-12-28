# Using Marmor with AI Agents

Marmor is a 13–19 MB native (~6.8 MB WASM) pure-Rust headless 3D polyhedral modeling engine built so any LLM or coding agent can create, inspect, and export watertight 3D models in milliseconds with minimal token overhead.

---

## 1. Connect via MCP (`marmor-mcp`) — Recommended

`marmor-mcp` is a stateful stdio JSON-RPC 2.0 server with **4 tools** totaling **~1,700 `o200k` tokens** (including the compact `Marmor-Pipe` syntax spec and advertised topic ops), with full Native ↔ WASM (`marmor-3d-mcp`) parity, automatic zero-token-when-clean lint on `eval`, and optional `--log <path>` / `MARMOR_MCP_LOG` JSONL session journaling.

Build the binary once:
```bash
cargo build --release
```

Add to your MCP client config (Claude Code, Cursor, Codex, Antigravity, etc.) — either zero-install via npm (`marmor-3d`) or pointing directly at the compiled native binary:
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

> Also see [`docs/agent-setup.md`](docs/agent-setup.md) for an agent-driven interactive setup runbook and [`SKILL.md`](SKILL.md) for the core Agent Skill. The topic skills in [`skills/`](skills) go deeper: `marmor-modeling`, `marmor-organic` (trees, plants, rocks, creatures: sculpt, quads, bake), `marmor-reference` (working from a picture), `marmor-topology`, `marmor-uv` (custom textures), `marmor-texturing`, `marmor-environments` (large buildings, trim sheets), `marmor-game-assets`, `marmor-hard-surface` (bevels, panels, shading), `marmor-vehicles`, `marmor-weapons-props`, `marmor-characters`, `marmor-faces` (blinks, speech, blend shapes), `marmor-hair` (hair cards), `marmor-facial-hair` (brows, lashes, stubble, beards), `marmor-materials` (146 materials, PBR numbers), `marmor-rendering` (photographs, light, camera), `marmor-animation` (clips, timing, walk cycles, GIF films), `marmor-modular-kits`, `marmor-film-assets`, `marmor-engines` (Unity, Unreal, Godot, three.js, Roblox) and `marmor-performance` (budgets, LODs). Read one with `marmor skills uv`; `marmor skills --install` copies all of them to where agents look.

### Exposed Tools
| Tool | Purpose |
|---|---|
| `eval` | Execute transactional `Marmor-Pipe` code (`strict: true` auto-rolls back any non-manifold result); scalar variables persist across `eval` calls; delta-first `observe()` collapses unchanged healthy parts on >2-part incremental edits and emits `sync:` only when prior renders/exports go stale. Pass `out: ["preview.png", "part.glb", ...]` (with optional `scene`, `size`, `view`) to build, render, and export in **1 turn**. |
| `inspect` | Inspect scene invariants without mutating state, drill into one part with compiled CAD facts (`part: "name"` — invariants, sync status, planes, cylindrical bores/bosses, symmetry, `min`/`p01`/`med` wall thickness), run deterministic Layer A craftsmanship lint + pairwise assembly contact graph (`lint: true`), or load a progressive spec (`topic`: `bevel`, `deform`, `curves`, `uv`, `remesh`, `scene`, `surface`, `fit`, `edit`, `modifiers`, `topo`, `procedural`, `sculpt`, `attributes`, `materials`, `painting`, `baking`, `tiling`, `materials_list`). |
| `tx` | O(1) copy-on-write state control: `checkpoint`, `rollback`, `undo`, `reset` (rolls back both geometry and scalar variables). |
| `export` | Export to `.glb` (glTF 2.0 Y-up, PBR, UVs: Blender's primitive UV map by default, or from the UV ops), `.gltf` with its images as files (native program and `marmor-mcp` only; for Unity with large textures), `.usdz` / `.usda` (OpenUSD), faceted `.step` (planar faces), `.3mf`, `.stl`, `.obj`, `.svg` blueprint, `.blend` (via Blender bridge), or render a zero-GPU studio `.png` preview (`16–170 KB`, about 12 ms at 512 px) or a `.gif` film (a turn of the model, or the clip of `view: "iso@open"`). Supports `paths: [...]` batching, `scene: true` multi-part export/render, and `view: "quad\|front\|back\|right\|left\|top\|iso"`. |

---

## 2. Use via Shell / Unix CLI (`marmor`)

If your agent already has a shell tool, you don't even need MCP—pipe scripts directly into `marmor`:

```bash
# 1. Read the compact zero-shot language spec (~1,150 o200k tokens) and optional topics
marmor spec
marmor spec --topic deform   # also: bevel, curves, uv, remesh, scene, surface, fit, edit, modifiers, topo, procedural, sculpt, attributes, materials, painting, baking, tiling, materials_list

# 2. Build, verify watertightness + zero-overhead critique, export CAD/mesh, and render a 4-view preview in ~15 ms
#    (Add --scene for multi-part scripts so ALL named parts export/render together!)
marmor eval --strict --critique --scene --out part.glb --render preview.png --draw blueprint.svg <<'EOF'
flange = box(4, 2, 0.4)
  | mat("steel", color=(0.55, 0.68, 0.85), metallic=0.9, roughness=0.25)
  | cut(cyl(0.5, 1))
  | cut(cyl(0.25, 1), at=[(-1.4,-0.5,0), (-1.4,0.5,0), (1.4,-0.5,0), (1.4,0.5,0)])
section(flange, 0.0)
EOF

# 3. Standalone deterministic geometric lint + pairwise assembly contact graph
marmor lint --json script.marmor
```

Example compact diagnostic returned to the agent (~85 tokens):
```text
OK [25.82ms] parts=1 tris=676
- flange: V=330 F=175 WT=ok NM=0 B=0 g=5 vol=2.576 bbox=[-2.00,-1.00,-0.20]..[2.00,1.00,0.20] size=[4.00,2.00,0.40]
  tags: back(1) bool:cut(160) bottom(5) front(1) left(1) right(1) side(160) top(6)
diff: +flange (vol=2.576)
query: section(flange, z=0.000): loops=6 area=6.4393 perim=21.4096 xy=[-2.000,-1.000]..[2.000,1.000] size=[4.000,2.000]
```

---

## 3. Token-Efficient Agent Loop

1. **Batch Into 1 Turn With Fused `eval(out=[...])`**: Write the complete part or assembly parametrically and pass `out: ["preview.png", "assembly.glb", "blueprint.svg"]` (with `scene: true`, `view: "iso"|"quad"`) directly to `eval` to build, render, and export in a single tool call (`6.0 -> 1.0` median turns). Use persistent scalars, `def name(p1, p2=default) = expr` macros, `[expr for i in range(n) if i % 2 == 0]` and `for i, (x, y) in enumerate(points)` list comprehensions, `gear(...)`, and `tan`/`atan`/`atan2`. Prefix temporary helpers with `_` (`_tmp = ...`); use `del("name")` to remove stale parts.
2. **Verify Invariants, Contacts & Critique**: Check `WT=ok NM=0 B=0`, `size=[x,y,z]`, `vol`, and Euler genus `g` in the delta-first diff (on >2-part edits, unchanged healthy parts collapse to one line). Use `inspect({ part: "name" })` to drill into one part (-82% tokens) or `inspect({ lint: true })` / CLI `--critique` to detect floating shells, paper-thin walls, grazing gaps, and volumetric part interpenetration (0 extra tokens on clean builds). `tris=` counts what an engine draws. A `FLOATING_PART` line comes with every scene build: that piece touches nothing, and the line gives the move that seats it.
3. **Skip Routine Checkpoints & Watch `sync:` Staleness**: `eval(strict=true)` auto-rolls back on any error or non-manifold result. Only call `tx(action="checkpoint", tag="v1")` before genuinely exploratory edits. If `sync: rev=rN render=rM(stale) export=rM(stale)` appears after an edit, re-export before finishing.
4. **Save Into `output/<asset-name>/`**: Keep the script, the exported model, `preview.png`, any other renders and the user's reference pictures (`reference/`) together in that folder of the user's project from the first build on, not in a temp folder, and name the folder when you finish.
5. **Preview Multi-Part Assemblies Cleanly**: Render a `quad` (`Front / Right / Top / Iso`) or single (`iso`/`front`/`top`) studio preview via `eval(out=["preview.png"], scene=true, view="iso")` or `export(paths=["preview.png", "scene.glb"], scene=true)` with zero GPU. `scene: true` renders all named scene parts together with their materials — do not boolean-merge a dummy assembly just to preview.

### Realistic Materials, Textures and Game Assets

Model, then paint, then bake last. Paint works in 3D (no UVs), follows later edits, and shows only after `bake()` or `game_ready()`:

```text
crate = box(1, 1, 1) | bevel(all, 0.04, 2) | smart_mat("painted_steel", color="#3F6B52", wear=0.35, dirt=0.4)
  | text_decal("A-7", size=0.15) | decal("hazard_stripes", position=(0, -0.35), size=(0.8, 0.12))
bake(resolution=1024)
```

`game_ready(target_tris=8000, texture_size=2048, name="crate")` instead of `bake()` adds LODs, a collision shape and a report; parts with a `joint` (wheels, doors) stay separate on their pivots, each with its own LODs. `animate("open", "door", [(0, 0), (1.2, 80)])` adds a clip to the file; `view: "iso@open"` shows it. `.glb` embeds the textures; `out/unity.textures` (or `unreal`, `godot`, `three`) writes them as files. Topics: `painting`, `baking`, `materials`; workflow and pitfalls in the [`marmor-texturing`](skills/marmor-texturing/SKILL.md) and [`marmor-game-assets`](skills/marmor-game-assets/SKILL.md) skills. Large buildings need repeating textures instead: topic `tiling`, skill [`marmor-environments`](skills/marmor-environments/SKILL.md).

### Matching a Reference Drawing (Measured Camera + Reference Fit)

To check a model against an orthographic reference sheet (blueprint, turnaround) without Blender, write a calibration JSON that registers each drawn view (image, crop, origin pixel, px per unit, `view` or `right`/`up` axes, and a traced `outline` / `outline_px` or a binary `mask`; mark unreliable views `"informational": true`). Full schema: `marmor spec --topic fit`.

```bash
marmor fit --ref ref.json model.marmor --out fit.png --tol 2 --json   # exit 0 pass, 4 outside tolerance
marmor render model.marmor --out side.png --view back --origin-px 315,260 --scale 4.66 --size 560x270 --mode mask --transparent
```

MCP: `inspect({ fit: "ref.json", tol: 2, out: "fit.png" })` returns the per-view report plus the overlay inline; `eval`/`export` accept `camera: {view, center|origin_px, scale, size, mode: "mask", background: "transparent"}` for pixel-registered PNGs. Per view you get IoU, Hausdorff and mean contour distance (px and model units), % within band, PASS/FAIL against the ±tol profile band, and ranked worst-deviation runs with model coordinates. Overlay colours: red = model outside the reference, blue = model inside, green = tolerance band.

---

## 4. Zero-Syntax-Error Constrained Decoding (GBNF)

For local or self-hosted inference engines (`llama.cpp`, `vLLM`, `XGrammar`), export the formal GBNF grammar directly from the CLI or repo:

```bash
marmor spec --gbnf > marmor_pipe.gbnf
# or use grammar/marmor_pipe.gbnf directly
```

---

## 5. Common Pitfalls & Best Practices

- **Cutting through-holes cleanly:** Make cutting cylinders slightly taller than the target plate (e.g., `cyl(0.5, 1.0)` for a `0.4` thick plate) to avoid grazing coplanar caps.
- **Plates, doublers and skin patches on a curved hull:** imprint the outline with a tag, `separate("h", by="selection", faces="tag:pl", keep=true, prefix="plate")`, then `plate | thicken(t, offset=1)`; the plate sits flush on the hull's own facets. Do not grow a skin of the hull and cut the hull out of it (z-fights and slivers). Recipe with bevel and bolts: [`docs/reference/language-and-formats.md`](docs/reference/language-and-formats.md#knife-and-imprint).
- **Multi-hole patterns:** Pass `at=[(x1,y1,z1), ...]` or a list comprehension `at=[(r*cos(2*pi*i/n), r*sin(2*pi*i/n), 0) for i in range(n)]` in a single `| cut(...)` or `| add(...)` call—Marmor automatically batches pairwise-disjoint booleans in one pass.
- **Meshing spur gears:** `gear(z, module=m, h=h, bore=...)` places tooth 0 on `+X`; position a mating gear at center distance `m * (z1 + z2) / 2` and rotate it around Z by `180 / z2` degrees when `z2` is even (`0` degrees when `z2` is odd).
- **Sharp revolved/mechanical subsurf:** Use `subsurf(1, crease=true)` if you want smooth curvature without shrinking sharp rims (edges whose faces meet at 55° or more stay sharp; `crease=30` sets the angle).
- **Multi-part scenes & translucency:** Always pass `--scene` (CLI) or `scene: true` (MCP) when exporting/rendering scripts with multiple named parts — never boolean-merge separate objects just to export them together (`--scene` supports `.glb`, `.gltf`, `.usdz`, `.usda`, `.blend`, `.obj`, `.3mf`, `.stl`, `.step`, `.png`, `.gif`, `.svg`). For steam, glass, water, or lamps, use `mat(..., color=(r,g,b[,a]), alpha=, transmission=, ior=, emissive=(r,g,b), emissive_strength=, double_sided=)` (colors are display sRGB and automatically converted to linear RGB in `.glb`).
- **Exporting for downstream tools:** Use `.glb` for web/Blender/Three.js (glTF 2.0 Y-up, sRGB→linear PBR materials + `alphaMode: "BLEND"` + `KHR_materials_transmission`/`emissive_strength` + UVs: primitives carry Blender's Generate UVs map, `unwrap()` and the UV ops replace it, `calc_uvs=false` leaves none; pass `--scene` / `scene: true` for multi-part scenes), faceted `.step` (watertight planar-face ISO 10303-21 solid; supports multi-solid `--scene`), `.3mf`/`.stl` for 3D printing (model in mm? start the script with `units("mm")` so `.3mf`/`.step` declare millimetres; `.3mf` supports multi-object `--scene`; `.stl`/`.obj` have no unit field and keep model units; `.obj` writes a `.mtl` material library beside it (the native command only, not the npm one) and supports multi-object `o <name>` `--scene`), `.svg` for dimensioned blueprints (supports `--scene` / `scene: true`), and `.blend` via Blender bridge.
