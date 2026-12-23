# Marmor roadmap for PBR materials, smart painting and game-ready assets

**Status — Proposal.** All new commands, module names and export presets below are design sketches. They are not a specification of released features or a delivery commitment.

## Progress

| Milestone | State |
|---|---|
| v1 Textures and embedded GLB images | Built, December 2026. See [Image textures](reference/language-and-formats.md#image-textures). Height maps wait for v5, where the baker turns them into normals. |
| v2 Patterns, noise, triplanar mapping | Built, December 2026: `paint(mask=, pattern=, mapping=, image=)`. See [Painting](reference/language-and-formats.md#painting). |
| v3 Geometry masks | Built: curvature, AO, thickness, position, normal and part ID, with `mesh_maps()` to look at them. |
| v4 Smart materials and weathering | Built: 24 materials, `edge_wear`, `dirt`, `dust`, `rust`, `scratches`, decals, lettering and strokes. |
| v5 Baker | Built on the CPU: shared atlas, high to low, height into normals, tangents in the `.glb`. See [Baking](reference/language-and-formats.md#baking-and-game-ready-assets). |
| v6 Game-ready assets | Built: `game_ready()` with LODs, collision and a report; texture folders per engine; moving parts keep their pivots and have their own LODs. `inst` copies are not supported yet. |
| v7 AI workflow | Partly: help topics, usage hints on errors, skill and docs. Painting from a reference picture is not started. |
| v8 GPU and interactive painting | Not started; scope it separately, as planned below. |

**What was learned**

- **No new dependencies.** Marmor already had PNG and JPEG, noise and Voronoi functions, a ray-casting BVH, UV unwrapping and island packing. That covers `image`, `fastnoise-lite`, `bvh` and `xatlas` in the dependency table.
- **One material layout.** `MaterialMaps` in `crates/marmor-core/src/texture.rs` stores images in glTF's channel layout. Export, import, preview and the baker all use it.
- **Paint is kept in 3D.** Each painted part remembers its original coordinates in hidden data layers, so paint follows moves and booleans and is only turned into images at the end.
- **The npm package** has all this too, with textures up to 2048 px; texture folders for engines stay native only.

## Goal

Let an agent take an editable Marmor model from bare geometry to a textured, optimized game asset in one reproducible, headless workflow. Keep the source model intact. A CPU-only machine should be able to produce the baseline result without Blender, a painting application or a downloaded texture library.

Use the industrial canister as the first test asset. Keep the shaped shell, recessed panels, handle, caps and liquid gauge as geometry. Use paint layers for worn cream enamel, bare metal along exposed edges, dirt in the stamped recesses, rust below fasteners and hazard markings. Bake small screws and seams where they do not affect the silhouette.

The five priorities for this art style are edge wear, cavity dirt and ambient occlusion (AO), layered paint and metal, automatic baking, and decals. Interactive brushes and GPU acceleration can follow once the exported results are reliable.

## Starting point

Marmor already has named materials with scalar PBR properties, emission and transmission, UV operations, mesh attributes, face tags and selections, a CPU preview renderer, GLB export, and native Rust and WASM targets. Begin with a code audit to establish which attributes survive booleans, bevels, remeshing and export. Check UV overlap, renderer capabilities, binary size and memory limits before choosing dependencies.

## Delivery order and effort

These are rough engineering estimates for one experienced Rust graphics developer working full-time. Difficulty is relative, on a scale of 1–10.

| Milestone | Scope | Difficulty | Effort | Acceptance check |
|---|---|---:|---:|---|
| v1 | Texture-backed PBR and embedded GLB images | 3 | 1–2 weeks | A textured test asset opens offline with correct color and data channels |
| v2 | Procedural patterns, noise and triplanar mapping | 4 | 1–2 weeks | A fixed seed reproduces the same pattern across adjoining faces |
| v3 | Curvature, AO and geometry masks | 6 | 2–3 weeks | Exposed edges, flat triangulation and cavities produce distinct masks |
| v4 | Layered smart materials and weathering | 6 | 2–3 weeks | Changing wear exposes the substrate consistently across PBR channels |
| v5 | UV atlas and production texture baker | 8 | 3–5 weeks | The canister exports with padded islands and no visible seam bleed at target mip levels |
| v6 | Decals, stamps and procedural painting | 5 | 1–2 weeks | Labels and stripes bake without extra mesh parts |
| v7 | High-to-low baking, optimization and LODs | 8 | 3–5 weeks | The optimized asset meets a chosen triangle budget and passes visual comparison |
| v8 | Optional GPU backend and interactive painting | 9 | Scope separately | Compare CPU and GPU output and measure brush latency |

**First useful prototype — 6–10 weeks.** Limit this to existing usable UVs, a minimal rasterizer, one painted metal preset and an embedded GLB. Start rasterization and UV validation alongside v1–v2 so v3–v4 can produce exportable tests before the full atlas system lands.

**Broader delivery — 13–22 weeks for v1–v7 if sequential.** Allow roughly 4–8 months for a mature workflow depending on the audit, quality targets, WASM constraints and optional features. Re-estimate after the first end-to-end export.

### Component estimates

These break down overlapping work within the milestones. Do not add them to the milestone totals.

| Component | Difficulty | Effort |
|---|---|---:|
| Extended PBR properties | Easy | 3–5 days |
| Image loading and GLB embedding | Easy | 3–5 days |
| UV unwrapping and packing improvements | Medium | 1–3 weeks |
| Procedural noise and patterns | Easy | 3–5 days |
| Curvature and edge detection | Medium | 1 week |
| AO baking | Medium | 1–2 weeks |
| Smart materials | Medium | 2–3 weeks |
| Texture baking engine | Hard | 2–4 weeks |
| High-to-low projection | Hard | 3–5 weeks |
| Decals and paint layers | Medium | 1–2 weeks |
| Interactive brush painting | Hard | 4–8 weeks |
| GPU acceleration | Hard | 3–6 weeks |

## 1. Texture-backed materials

Extend named materials with base color, metallic, roughness, normal, AO, height, emissive, opacity and clearcoat maps. Keep scalar defaults for untextured models. Treat base color and emissive RGB as sRGB and numeric maps as linear data. Define alpha modes, texture transforms, normal conventions and fallbacks for unsupported target channels. Height can drive baked normals even when the target has no height input.

```python
body = box(2, 1, 1)
    | mat("painted_steel", color="#E8DDC6", metallic=0.15,
          roughness=0.48, normal="steel_normal.png",
          roughness_map="roughness.png")
```

Support UV, box, triplanar, cylindrical and world-space mapping. Prioritize triplanar sampling for complex shapes. Define object and world coordinates explicitly so a material can follow a moving part or span an assembly. Procedural sampling can work without a UV layout during authoring. A conventional baked texture still needs target UVs.

## 2. Geometry analysis and masks

| Map | Painting use |
|---|---|
| Signed curvature and convexity | Paint chips, polished edges and exposed metal |
| Concavity and AO | Cavity grime, contact shadows and rust |
| Edge distance | Wear width in physical units |
| World position and normals | Height gradients, directional dust, snow and streaks |
| Thickness | Material-dependent surface effects |
| Material and object IDs | Selective painting and per-component variation |

```python
body = body | mesh_maps(curvature=true, ao=true, thickness=true,
                        position=true, resolution=1024)
```

Preserve edge provenance from primitives, bevels and booleans where feasible. Ignore coplanar triangulation edges. Define a geometric fallback when remeshing loses provenance. Test sharp edges, broad bevels, concave cuts and adjacent parts separately. Allow self-only or assembly-wide AO. Cache maps by geometry, transform, UV layout and bake settings so changing paint color avoids another ray pass.

## 3. Smart materials

```python
body = body | smart_mat("industrial_painted_steel", color="#E8DDC6",
                        wear=0.35, rust=0.18, dirt=0.25,
                        scratches=0.12, dust=0.15, seed=42)
```

Build presets as ordered, editable layers. Start with bare steel, primer and cream paint. Add roughness variation, chipped edges, scratches, oxidation, cavity dirt, directional dust, oil and fingerprints. Each mask controls several channels. A paint chip reveals steel color and metallic response, changes roughness and contributes a shallow height transition. Keep AO separate from base color to avoid double shading.

Start with one industrial preset. Expand toward roughly 20 deterministic presets once the layer model is stable.

| Industrial | Natural and construction | General |
|---|---|---|
| Painted steel | Granite | Rubber |
| Brushed aluminium | Sandstone | Hard plastic |
| Rusted iron | Copper ore | Soft plastic |
| Galvanized steel | Weathered wood | Leather |
| Oxidized copper | Concrete | Glass |
| Blackened steel | Mossy rock | Fabric |
| Worn brass | Cracked stone | Ceramic |

## 4. Programmable painting and decals

Use existing face selections, tags, material IDs and generated masks as paint targets. Give operations stable seeds and model-unit dimensions. Define layer ordering so artists can choose whether a label sits over dirt or weathers with the paint.

```python
body = body
    | paint(faces="tag:panel", color="#E67C32", roughness=0.45)
    | edge_wear(width=0.003, amount=0.6, irregularity=0.7, reveal="steel")
    | dirt(amount=0.4, cavities=0.8, bottom=0.6, color="#493526")
    | rust(source="bolts", direction=(0,0,-1), streaks=true, amount=0.35)
    | scratches(density=40, length=0.025, depth=0.0002, seed=12)
```

Support hazard stripes, serial numbers, warnings, logos, panel markings, leaks, printed text, screen graphics and surface stamps. Clip projections by facing direction, depth and target selection to prevent bleed through thin objects.

```python
body = body
    | decal("hazard_stripes", face="front", position=(0,0.15),
            size=(0.32,0.045), rotation=0, wear=0.3)
    | text_decal("FUEL-09", face="front", font="stencil", size=0.04)
```

For later brush painting, store replayable strokes with target IDs, position, radius, falloff, pressure and channel masks. Reuse the same layer evaluator for headless replay and interactive previews.

## 5. Texture baking and export

1. Validate mesh normals, scale, selections and source materials.
2. Reuse valid UVs or unwrap and pack a non-overlapping atlas with controlled texel density and padding.
3. Rasterize UV triangles into surface samples carrying position, normal, tangent frame, IDs and source coordinates.
4. Evaluate geometry masks and material layers at each sample. For high-to-low baking, project onto the source with a configurable cage or ray distance, restrict hits by part and report misses.
5. Supersample, resolve, normalize normal vectors, dilate island borders and test mip seams. Use MikkTSpace-compatible tangents for tangent-space normal maps.
6. Write separate maps or packed channels and embed textures in a self-contained GLB. Validate in target viewers.

```python
bake(resolution=2048, padding=16, samples=32,
     maps=["basecolor","normal","orm","emissive"], atlas=true)
```

Offer BaseColor.png, Normal.png, Roughness.png, Metallic.png, AO.png, Emissive.png and ORM.png. For ORM, pack occlusion in red, roughness in green and metallic in blue. Add export profiles for Unity, Unreal, Godot and Three.js. Verify each profile's normal orientation, color space and channel conventions with imported test assets.

## 6. Game-ready optimization

```python
game_ready(target_tris=8000, texture_size=2048, materials=1,
           lods=[1.0,0.5,0.2], collision="convex", bake_details=true)
```

Generate a derived mesh while preserving the detailed source. Remove hidden surfaces only where visibility is established. Protect silhouette edges, moving components, material boundaries and UV seams. Simplify small components, create the atlas, project details, consolidate compatible materials, generate LODs and collision proxies, then validate the export. Keep transparent glass separate when a single opaque material cannot represent it.

Report triangle counts per LOD, draw calls, texture memory, UV coverage, projection misses and unresolved intersections. Compare front, side, top and isometric renders against the source at intended viewing distances.

## 7. AI-first workflow

Keep the default language small. Expose deeper documentation through proposed MCP topics `inspect(topic="materials")`, `inspect(topic="painting")` and `inspect(topic="baking")`. Return concise diagnostics and optional mask previews. Make repeat runs deterministic for a fixed seed, engine version and settings.

```python
tank = box(0.6,0.4,0.8)
    | bevel(all,0.025)
    | smart_mat("painted_steel", color="#E9DDC7", wear=0.35, dirt=0.2)
    | edge_wear(width=0.004)
    | decal("hazard_stripes", face="front")
    | serial("IND-0842")

game_ready(target_tris=5000, texture_size=2048, atlas=true)
```

## 8. Proposed Rust architecture

Treat these as logical responsibilities. Confirm their locations against the existing crate layout during the audit.

```text
materials/   pbr.rs, texture.rs, mapping.rs, layers.rs, presets.rs
procedural/  noise.rs, voronoi.rs, scratches.rs, patterns.rs
painting/    masks.rs, weathering.rs, decals.rs, generators.rs
baking/      rasterizer.rs, curvature.rs, ao.rs, normals.rs, atlas.rs, dilation.rs
export/      gltf.rs, game_ready.rs
```

Implement a CPU reference path first. Share material evaluation between preview and baking. Tile large maps to bound peak memory, especially on WASM. Make expensive backends optional and benchmark binary size, peak memory and bake time on native and browser targets.

| Candidate dependency | Evaluation purpose |
|---|---|
| `image` | Image decoding and encoding |
| `fastnoise-lite` | Deterministic procedural noise |
| `rayon` | Parallel CPU work with a serial fallback |
| `bvh` | Ray acceleration for AO and projection |
| `mikktspace` | Tangent generation |
| `meshopt` | Simplification and mesh optimization |
| `xatlas` | UV atlas generation, subject to native dependency and WASM constraints |
| `wgpu` | Optional GPU acceleration after profiling |

Check licenses, maintenance, portability and overlap with in-tree code before adopting any dependency.

## First engineering review

Use a beveled cube, a recessed panel and the canister to establish a baseline. Record the current UV layout, material count, triangle count, export size and preview time. Demonstrate one textured GLB round trip, one curvature mask and one low-resolution CPU bake. Use those results to decide whether to reuse the current rasterizer, how to preserve edge attributes and where the atlas work belongs in the schedule.
