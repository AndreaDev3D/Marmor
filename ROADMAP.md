# Marmor Roadmap

A quick look at what works today, what's up next, and where to jump in. See [`CONTRIBUTING.md`](CONTRIBUTING.md) to get started.

## Works Today (`v0.8.0`)

- **Watertight pure-Rust mesh kernel:** booleans (with multi-hole batching), bevels, shell, crease-aware Catmull-Clark `subsurf`, voxel `remesh`, QEM `decimate`, `pipe`, `loft`, `sweep`, `thread`, `text3d`, and linear/radial patterns.
- **`Marmor-Pipe` & strict safety:** semantic selectors, relational placement (`on`, `align`), `clearance()` / `section()` queries, transactional rollback, strict-by-default manifold checks, and GBNF grammar.
- **Zero-GPU visuals & I/O:** 4-view studio PNG renderer, vector SVG blueprints, `.glb`/`.obj`/`.stl` import, and `.glb`/`.usdz`/`.usda`/`.step`/`.3mf`/`.stl`/`.obj`/`.svg`/`.blend` export; path-traced photographs and `.gif` films on the processor.
- **Rigs and clips:** bones, shape keys, sockets; clips that move parts on their joints, bones and faces, several clips in one `.glb` or USD file, kept by `game_ready()`.
- **Textures & game assets:** image textures, 146 procedural materials, weathering, decals and lettering, your own textures, trim sheets and texel density, CPU texture baking, and `game_ready()` with LODs, a collision shape and moving parts on their pivots.
- **Agent Skills:** a core skill and 20 topics in [`skills/`](skills), installed with `marmor skills --install`.
- **3D Printing Addon (`marmor-print` Tier 1):** Opt-in workspace crate (`crates/marmor-print`, excluded from `default-members` — `0 bytes` core impact) with 18 printer profiles, 9 materials, 6 heat-set insert specs, 9 pure-Rust DFM checks, 4-view DFM heatmap PNGs, auto-orientation, Deflate AMS/MMU `.3mf` + mm `.step` export, opt-in `--mcp` server, offline research RAG KB (`research/`), and a 222-test E2E suite (`tests/e2e/`).
- **Distribution:** 13–19 MB native CLI/MCP (`static-release`), ~6.8 MB WASM npm package (`marmor-3d`), and opt-in `marmor-server`.

## Up Next

| Track | Focus | Notes / Blueprint | Milestone |
|---|---|---|---|
| **Core & Craftsmanship** | Curved-tool fuzzing, bevel clamping, `--critique` lint, `assert` spatial contracts, cutaway previews | [`contribute/craftsmanship.md`](contribute/craftsmanship.md) | [Milestone #1](https://github.com/wrong-nebula/sculta/milestone/1) |
| **3D Printing (`marmor-print` Tier 2/3)** | Tier 1 shipped (`crates/marmor-print`); next: SLA suction-cup/hollowing, 2D plate nesting, auto-split dovetails, PIP hinges/joints, `@marmor-3d/print` WASM, optional slicer CLI & LAN dispatch | [`contribute/marmor-print.md`](contribute/marmor-print.md) | [Milestone #2](https://github.com/wrong-nebula/sculta/milestone/2) |
| **Unreal Engine (`marmor-ue`)** | Opt-in crate: `UCX_`/`UBX_` collision hulls, lightmap UV2, auto-LODs, `.usda` with collision and variants for Unreal (the core writes plain USD already) | [`contribute/marmor-ue.md`](contribute/marmor-ue.md) | [Milestone #3](https://github.com/wrong-nebula/sculta/milestone/3) |

*Later / Deferred:* Curvature-aligned quad retopology (`marmor-retopo`) — feasibility note in [`contribute/retopo.md`](contribute/retopo.md).

## Separate Companion Apps (Out of Core Scope)

To keep Marmor's modeling kernel fast and tiny, these are planned as separate companion apps/addons that consume Marmor's `.glb` output rather than living in core:

- **Real-time renderer** (fog, light under skin, hair, glare): beyond the path-traced photographs that are built in.
- **Animation retargeting, IK and motion capture** (bones, weights, shape keys and clips of all three are in the core).
