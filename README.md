# Marmor

> Marmor is a modified version of [Forma](https://github.com/wrong-nebula/sculta) by wrong-nebula (upstream is now called Sculta), under the same GPL-3.0-or-later licence. See [NOTICE](NOTICE) for what changed.

**A 11–17 MB native / ~6.8 MB WASM pure-Rust headless 3D polyhedral modeling engine built for AI agents — CLI, WASM, and MCP server.**

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/marmor-logo-on-dark.png" />
    <img src="assets/brand/marmor-logo-light.png" alt="Marmor" width="440" />
  </picture>
</p>

<p align="center"><em>Solid modelling for AI agents</em></p>

Marmor replaces headless Blender's 3D mesh modeling, boolean, and studio-preview workflow for AI agents with a single pure-Rust binary—trading the 1 GB desktop stack and brittle `bpy` scripting for a compact declarative pipe language (`Marmor-Pipe`), semantic edge/face selectors, strict-by-default manifold CSG booleans, transactional snapshots, and a built-in zero-GPU studio renderer.

| Metric | Headless Blender 5.1 (`bpy`) | **Marmor** | Difference |
|---|---:|---:|---:|
| **Start, build a part, export `.glb`** (median of 12 parts) | 1,886 ms | **26 ms** | **72× faster** (33× to 96× by part) |
| **Install size** | 1,020 MB | **11–17 MB** native (**~6.8 MB** WASM) | **60× smaller** on Windows |
| **Peak memory, one part** | 189 MiB | **8 MiB** | **24× less** |
| **MCP tool listing** | — | **~1,700 `o200k` tokens** (4 tools, Native = WASM) | |

<sub>Measured on 17 December 2026 with Marmor 0.4.5 and Blender 5.1.0 on one Windows 11 PC (Intel i7-8700) that was also compiling other code, so absolute times are on the slow side. Every run is a fresh process on both sides; the two programs ran alternately, 24 runs per part each. Native sizes are the release builds of `marmor` 0.7.0: 11.3 MB (macOS, Apple silicon), 13.2 MB (macOS, Intel), 14.1 MB (Linux x86_64), 17.1 MB (Windows).</sub>

The original author also compared how well language models use each tool. Those runs were made on Forma 0.4 and have not been repeated on Marmor: 79.1% of tasks passed with `bpy` against 95.5% with the pipe language, using 3.49× fewer completion tokens. Details are in [Benchmarks](#benchmarks).

---

## Gallery

Five models an AI coding agent built with Marmor scripts, each from one reference sheet. Left: the reference drawing. Right: the result, exported as `.glb` and rendered in Blender.

<p align="center">
  <img src="assets/brand/marmor-gallery.jpg" alt="Reference drawings next to the models built with Marmor: dispenser, tent, rifle, graphics card, motocross bike" width="100%" />
</p>

New in 0.6: painted, textured game assets. Each model below comes from one `.glb` made by `game_ready()`, shown at its three levels of detail and rendered in Blender.

<p align="center">
  <img src="assets/brand/marmor-game-assets.jpg" alt="A rally car, a cassette player and a sci-fi pistol built with Marmor, each at three levels of detail with its triangle count" width="100%" />
</p>

---

## Features

- **Declarative `Marmor-Pipe` Language:** Chain primitives and ops cleanly (`box | bevel | shell | cut`) with semantic selectors (`vertical`, `top_rim`, `bottom_rim`, `outer_rim`, `top`, `sides`)—zero fragile integer vertex indices.
- **Fast, Watertight Pure-Rust Kernel:** Double-precision polyhedral mesh kernel (watertight manifold polygons/triangles), BVH-localized booleans with automatic batch chunking & fallback for multi-hole patterns, Link-Condition coplanar mesh simplification, ring-preserving bevels, shell/solidify, crease-aware Catmull-Clark subsurf, `pipe`, `loft` (`segs` 8..128), helical `thread`, `sweep`, `text3d`, and `pattern_linear`/`pattern_radial`.
- **Spatial Constraints, Feature Queries & Deterministic Craftsmanship Lint:** Relational placement (`| on(base)`, `| align(axis, min|center|max, val)`), BVH-accelerated 3D `clearance(a, b)`, 2D `section(part, z)` loop/area queries, deterministic `features(part)` geometric fact extraction (planes, bores/bosses, symmetry, `min`/`p01`/`med` wall thickness — cached lazily per part and available via `marmor inspect <mesh>` or MCP `inspect(part=...)`), Euler genus (`g`) diagnostics, and `marmor lint` / `--critique` / MCP `inspect({ lint: true })` (zero-ML-weight craftsmanship checks + pairwise assembly contact graph: `INTERSECTING`, `CONTACT`, `NEAR_GAP`, `DISJOINT`; emits 0 extra tokens on clean builds).
- **Zero-GPU Rendering & Blueprints:** Built-in 4-view (`quad`) or single-view (`front|back|right|left|top|iso`) studio PNG renderer with branchless SSAO-lite + depth silhouettes + L1-streaming pure-Rust Deflate compression (`16–170 KB` PNG in about 12 ms at 512 px), plus dimensioned 1200×900 vector SVG technical blueprints (`marmor draw`).
- **Procedural Materials, Texture Baking & Game Assets:** `smart_mat("oak", age=0.6, scale="real")`: 146 materials ([pictures](docs/reference/materials.md)), weathering, decals and stencil lettering, painted in 3D without UVs. `--view iso+photo` takes photographs with soft light, reflections and refraction on the CPU. `bake()` turns them into one PBR texture set on the CPU, `bake(from=high)` carries detail onto a simple model, and `game_ready()` makes LODs with a collision shape. Texture files come packed for Unity, Unreal, Godot or three.js. The npm package has the same, with textures up to 2048 px and without the texture folders. See [Painting](docs/reference/language-and-formats.md#painting).
- **Rigs, Animation & Talking Faces:** joints, bones with automatic weights, shape keys, sockets, and clips that move all of them: `animate("walk", "LeftLeg", turn=[...])`, `animate("talk", "jawOpen", shape=[...])`. `game_ready()` keeps the skeleton, the keys and the clips on every level of detail and keeps triangles where the model bends. `.gif` films show a clip from any camera, `iso+rig` shows bones and joint axes. See [Animation clips](docs/reference/language-and-formats.md#animation-clips).
- **Universal Import, Decimation & Export:** Pure-Rust `.glb` (glTF 2.0 Y-up), `.obj`, and `.stl` importers (`load("item.glb")`), topology-preserving QEM mesh decimation (`| decimate(0.5)`), native `.glb` (PBR, plus LSCM/triplanar UVs after a UV op), `.usdz` / `.usda` (OpenUSD), faceted ISO 10303-21 `.step` (watertight planar-face solid; no analytic cylinders/NURBS), `.3mf`, `.stl`, `.obj`, `.svg`, `.png`, `.gif` films of clips and turntables, and `.blend` (via optional Blender bridge). Declare your model unit with `units("mm")` (or `marmor eval --unit mm`; default metres) and `.3mf`/`.step` carry it, `.glb` is scaled to metres.
- **Optional Headless Server (`marmor-server`):** Separate opt-in HTTP/1.1 worker crate (`cargo build --release -p marmor-server`, compact static binary, ~17 MB `FROM scratch` `Dockerfile` image holding `marmor-server` and `marmor`) with zero impact on the core `marmor` CLI, `marmor-mcp`, or `marmor-3d` npm/WASM bundle.

---

## Quickstart

### Option 1 — Zero-Install via npm (Cross-Platform WASM)

```bash
npx -y marmor-3d eval --strict --out flange.glb --render flange.png --draw flange.svg <<'EOF'
flange = box(4, 2, 0.4)
  | mat("brushed_steel", color=(0.55, 0.68, 0.85), metallic=0.9, roughness=0.25)
  | cut(cyl(0.5, 1))
  | cut(cyl(0.25, 1), at=[(-1.4,-0.5,0), (-1.4,0.5,0), (1.4,-0.5,0), (1.4,0.5,0)])
section(flange, 0.0)
EOF
```

### Option 2 — Build Native Rust Binary (11–17 MB with `--profile static-release`)

```bash
git clone https://github.com/AndreaDev3D/Marmor.git
cd Marmor
cargo build --release
./target/release/marmor eval --strict --out flange.glb --render flange.png --draw flange.svg <<'EOF'
flange = box(4, 2, 0.4)
  | mat("brushed_steel", color=(0.55, 0.68, 0.85), metallic=0.9, roughness=0.25)
  | cut(cyl(0.5, 1))
  | cut(cyl(0.25, 1), at=[(-1.4,-0.5,0), (-1.4,0.5,0), (1.4,-0.5,0), (1.4,0.5,0)])
section(flange, 0.0)
EOF
```

<p align="center">
  <img src="assets/brand/marmor-one-call.png" alt="One call returns a four-view preview, a compact report and the exported files; selectors pick edges and faces by name; a step that cannot give a closed solid fails with the reason" width="100%" />
</p>

---

## For AI Agents

Marmor is designed for drop-in agent use via **MCP**, **CLI**, **Agent Skills**, or **GBNF constrained decoding**:

- **Let your coding agent set Marmor up:** paste into Claude Code, Codex, Cursor, or Antigravity:
  ```text
  Run `curl -fsSL https://raw.githubusercontent.com/AndreaDev3D/Marmor/main/docs/agent-setup.md`, read all of it, and set up Marmor for me.
  ```
- **Agent setup runbook:** [`docs/agent-setup.md`](docs/agent-setup.md)
- **Agent Skills:** a core skill ([`SKILL.md`](SKILL.md)) and 20 topics ([`skills/`](skills)), with real sizes, budgets and the tricks of people who model for games and film: modeling, hard surface, vehicles, weapons and props, characters, faces, organic shapes, reference pictures, topology, UVs, materials, texturing, rendering, animation, environments, modular kits, game assets, engines, performance, film assets. Install them with `npx -y marmor-3d skills --install`, or in Claude Code together with the MCP server: `/plugin install marmor --marketplace AndreaDev3D/Marmor`
- **Machine-readable index:** [`llms.txt`](llms.txt)
- **Full agent integration guide:** [`AGENTS.md`](AGENTS.md)
- **Constrained-decoding grammar:** [`grammar/marmor_pipe.gbnf`](grammar/marmor_pipe.gbnf) (`marmor spec --gbnf`)

### MCP Server Setup (`marmor-mcp` / `npx -p marmor-3d marmor-3d-mcp`)

Add Marmor's MCP server (4 tools: `eval`, `inspect`, `tx`, `export` — **~1,700 `o200k` tokens** total, with fused `eval(out=[])`, batched `export(paths=[])`, named `view`, `inspect(part/lint)`, delta-first `observe()`, staleness `sync:`, and opt-in `--log` JSONL session journaling across native & WASM) to any MCP client:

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

Or invoke directly from any shell-capable agent:
```bash
marmor spec                                                # ~1,150-token language reference
marmor eval --strict --critique --out out.glb script.marmor # transactional eval + 0-tok clean critique
marmor inspect part.stl                                    # invariants + compiled CAD facts (planes, bores, wall thickness)
marmor lint --json script.marmor                            # Layer A geometric lint + contact graph
marmor render --out preview.png script.marmor               # 4-view studio PNG (zero GPU)
marmor draw --out blueprint.svg script.marmor               # dimensioned vector engineering blueprint
```

---

## npm Package (`marmor-3d`)

[![npm version](https://img.shields.io/npm/v/marmor-3d?color=7ae08c&label=npm%20marmor-3d)](https://www.npmjs.com/package/marmor-3d)

Install or run Marmor's zero-dependency WebAssembly engine directly from npm ([**npmjs.com/package/marmor-3d**](https://www.npmjs.com/package/marmor-3d)) on macOS, Linux, Windows, or in JavaScript/TypeScript:

```bash
npm install marmor-3d          # JS/TS ESM + WASM library + CLI + MCP server
npx -y marmor-3d eval --strict --out part.glb script.marmor
npx -y -p marmor-3d marmor-3d-mcp  # stdio MCP server
```

```js
import { evalPipe, exportMesh, renderPng } from "marmor-3d";

const obs = await evalPipe(`flange = box(4, 2, 0.4) | cut(cyl(0.5, 1))`, { strict: true });
const glb = await exportMesh(`flange = box(4, 2, 0.4) | cut(cyl(0.5, 1))`, "glb");
const png = await renderPng(`flange = box(4, 2, 0.4) | cut(cyl(0.5, 1))`, 512);
```

---

## Where Marmor Runs (Edge, Cloud, Agent VMs & Air-Gapped Sandboxes)

Because `wasm/marmor.wasm` is a **~6.8 MB zero-import WebAssembly module** (zero WASI, zero top-level `node:*` imports) and the static builds are single LTO binaries (**11–17 MB** depending on the platform; no GPU, about 8 MB RAM for a small part), Marmor runs almost anywhere:

| Environment | Providers / Runtimes | How to Run |
|---|---|---|
| **Edge & Browsers** | Cloudflare Workers, Vercel Edge, Netlify Edge, Deno Deploy, Supabase Edge Functions, Fastly Compute, Chrome/Safari/Firefox | Zero-boilerplate on Cloudflare Workers (`workerd` auto-imports `marmor.wasm`); `marmor-3d/edge` + `marmor-3d/marmor.wasm` (or `fetch()`) everywhere else |
| **Serverless & Containers** | AWS Lambda (`x86_64` & Graviton `aarch64`), ECS/Fargate, App Runner, Cloudflare Containers, Google Cloud Run, Fly.io, Azure, Railway, Render | `npm install marmor-3d` on Node runtimes, static `musl` binary, or the ~17 MB `FROM scratch` [`Dockerfile`](Dockerfile) (`marmor-server`) |
| **Agent VMs & Notebooks** | `boat.dev`, Modal, E2B, Daytona, Google Colab, Kaggle, Codespaces, Gitpod | `npx -y marmor-3d`, `cargo build --release`, or static Linux binary |
| **No-Network Sandboxes** | ChatGPT VM (Code Interpreter / Custom GPTs), air-gapped AWS Lambda & containers | Upload `marmor-sandbox-linux-x86_64.zip` from GitHub Releases (static `marmor` + zero-dep [`sandbox/marmor.py`](sandbox/marmor.py) + `SKILL.md` and `skills/`) |

### Cloudflare Workers / Edge / Browsers

`marmor-3d` has zero top-level `node:*` imports. On Cloudflare Workers, the `workerd` export condition automatically selects [`lib/workerd.mjs`](lib/workerd.mjs) (which statically imports `../wasm/marmor.wasm` for Wrangler's built-in `CompiledWasm` rule and auto-recovers the cached WASM instance if an isolate ever traps):

```js
// Cloudflare Worker (zero boilerplate, no nodejs_compat required)
import { exportMesh } from "marmor-3d";

export default {
  async fetch(req) {
    const glb = await exportMesh(await req.text(), "glb", { strict: true });
    return new Response(glb, { headers: { "content-type": "model/gltf-binary" } });
  },
};
```

```js
// Vercel Edge / Netlify Edge / Fastly (import ends in .wasm to match bundler rules)
import marmorWasm from "marmor-3d/marmor.wasm";
import { exportMesh } from "marmor-3d";
const glb = await exportMesh("a = box(1, 1, 1)", "glb", { wasm: marmorWasm });

// Browser / Web Worker
import { loadMarmor } from "marmor-3d/edge";
const engine = await loadMarmor(fetch("/marmor.wasm"));
```

### No-Network Sandboxes (ChatGPT VM & AWS Lambda Python)

GitHub Releases include static `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` binaries (`marmor` CLI and `marmor-server`) plus a single-file offline kit (`marmor-sandbox-linux-x86_64.zip` containing `marmor`, [`sandbox/marmor.py`](sandbox/marmor.py), `SKILL.md` and the topic skills in `skills/`). `sandbox/marmor.py` automatically copies the binary to `/tmp/marmor` with `chmod +x` when mounted on a `noexec` volume (such as `/mnt/data` in ChatGPT's VM):

```python
import sys, zipfile
zipfile.ZipFile("/mnt/data/marmor-sandbox-linux-x86_64.zip").extractall("/tmp/marmor_kit")
sys.path.insert(0, "/tmp/marmor_kit")
import marmor

print(marmor.eval_pipe(
    "flange = box(4, 2, 0.4) | cut(cyl(0.5, 1))",
    out="/mnt/data/flange.glb",
    render="/mnt/data/flange.png",
))
```

---

## Documentation

Start from the [**Documentation Hub (`docs/README.md`)**](docs/README.md) or jump straight to a guide:

| Goal | Guide |
|---|---|
| Build your first watertight 3D part step by step | [Tutorial: Build your first watertight 3D part](docs/tutorials/first-part.md) |
| Connect Claude Code, Cursor, Codex, ChatGPT VM, or local LLMs | [How to connect AI agents (MCP, CLI, GBNF & Sandboxes)](docs/how-to/connect-ai-agents.md) |
| Embed `marmor-3d` in Node.js, Cloudflare Workers, Edge, or browsers | [How to embed marmor-3d in JS, Edge, and Browsers](docs/how-to/embed-wasm-js.md) |
| Deploy `marmor-server`, Docker, AWS Lambda, or offline sandboxes | [How to deploy Marmor (HTTP, Docker, Cloud & Sandboxes)](docs/how-to/deploy-http-server.md) |
| Author in `mm`/`in` or heal & decimate existing meshes | [How to work with units and process existing meshes](docs/how-to/units-and-mesh-processing.md) |
| CLI flags, exit codes, and native vs WASM parity | [Reference: CLI (`marmor` and `marmor-3d`)](docs/reference/cli.md) |
| `Marmor-Pipe`, `Marmor-DSL`, units, and format matrix | [Reference: Language, units, and formats](docs/reference/language-and-formats.md) |
| MCP schemas, JS/TS/Edge API, and HTTP endpoints & limits | [Reference: MCP, JS/TS/Edge, and HTTP APIs](docs/reference/apis.md) |
| Design rationale, 6-crate workspace, and transactional kernel | [Why Marmor exists](docs/explanation/why-marmor.md) · [Architecture](docs/explanation/architecture.md) |

---

## Benchmarks

All models were evaluated head-to-head on stock headless **Blender 5.3.0 (`bpy`)** vs **Marmor (`Marmor-Pipe`)** across 6 cross-category exact-dimension tasks (`flange_plate`, `pipe_tee`, `beveled_enclosure`, `hex_nut`, `subdiv_mug`, `pedestal_bowl`), verified independently with `trimesh` + `scipy` (Chamfer distance, Hausdorff-99, Generalized Winding Number Volumetric IoU, watertight/0-non-manifold checks, and 16-layer planar sliceability).

> **Where these numbers come from:** the benchmark runs in this section were made by the upstream project on Forma 0.4 (the version Marmor is derived from) and have not been repeated since the Blender-parity work, which enlarged the binary and slowed the kernel. Treat the speed, token and pass-rate figures below as upstream's results. The table at the top of this README holds what has been measured again on Marmor.

### 1. Cross-Lab Results — 12 Models Across 9 Labs (`low` reasoning)

| Model | `bpy` Pass (P@1 / P@3) | **Marmor Pass (P@1 / P@3)** | `bpy` Tokens (API / Comp) | **Marmor Tokens (API / Comp)** | `bpy` Mean IoU | **Marmor Mean IoU** | Comp Token Reduction |
|---|---:|---:|---:|---:|---:|---:|---:|
| `anthropic/claude-opus-5.5` | 4/6 · 6/6 | **6/6 · 6/6** | 15,139 / 9,333 | **6,140 / 731** | 0.973 | **0.980** | **12.77×** |
| `anthropic/claude-haiku-5.5` | 4/6 · 5/6 | **3/6 · 6/6**\* | 36,296 / 25,815 | **18,159 / 8,474** | 0.807 | **0.978** | **3.05×** |
| `google/gemini-4-neon` | 4/6 · 6/6 | **5/6 · 6/6** | 28,447 / 20,867 | **12,938 / 7,388** | 0.970 | **0.974** | **2.82×** |
| `google/gemini-4-hydrogen` | 3/6 · 5/6 | **5/6 · 6/6** | 27,794 / 18,297 | **10,157 / 5,020** | 0.818 | **0.989** | **3.64×** |
| `openai/gpt-6.2-astra` | 4/6 · 6/6 | **4/6 · 6/6** | 9,914 / 5,787 | **6,798 / 950** | 0.970 | **0.978** | **6.09×** |
| `openai/gpt-6.2-sol` | 4/6 · 6/6 | **4/6 · 6/6** | 10,333 / 6,239 | **7,126 / 1,243** | 0.968 | **0.972** | **5.02×** |
| `qwen/qwen4-max` | 2/6 · 4/6 | **4/6 · 6/6** | 43,265 / 36,827 | **19,161 / 12,133** | 0.651 | **0.965** | **3.04×** |
| `z-ai/glm-5.4` | 5/6 · 6/6 | **3/6 · 6/6** | 9,380 / 6,151 | **11,632 / 2,696** | 0.960 | **0.985** | **2.28×** |
| `x-ai/grok-4.7` | 5/6 · 6/6 | **4/6 · 6/6** | 88,001 / 76,397 | **30,024 / 14,558** | 0.966 | **0.972** | **5.25×** |
| `deepseek/deepseek-v4.1-flash` | 1/6 · 1/6 | **3/6 · 4/6** | 61,812 / 56,599 | **37,825 / 29,120** | 0.167 | **0.661** | **1.94×** |
| `tencent/hy4-flash` (`none`) | 1/6 · 1/6 | **3/6 · 5/6** | 52,799 / 22,079 | **10,497 / 1,574** | 0.159 | **0.924** | **14.03×** |
| `mistralai/mistral-large-4-0`† | 0/1 · 1/1 | **1/1 · 1/1** | 12,666 / 10,270 | **1,331 / 664** | 1.000 | **1.000** | **15.47×** |
| **Aggregate (67 paired trials)** | **55.2% · 79.1%** | **67.2% · 95.5%** | **395,846 / 294,661** | **171,788 / 84,551** | **0.768** | **0.944** | **3.49×** |

*\*On subsequent v0.2+ ring-preserving bevel fixes, `claude-haiku-5.5` improved to **6/6 (100%) Pass@1** (10,920 API tokens) and all 4 re-tested models hit **24/24 (100%) Pass@2** (`0.980` Mean IoU).*  
*†Completed 1 paired task (`flange_plate`: 1-shot Marmor vs 3-turn `bpy`) before upstream provider returned HTTP 400.*

### 2. Reasoning-Effort Scaling (`claude-haiku-5.5`, `gpt-6.2-sol`, `gemini-4-hydrogen`, `qwen4-max`)

| Reasoning Level | Paired Tasks | `bpy` Pass@3 | **Marmor Pass@3** | `bpy` API / Cost | **Marmor API / Cost** | `bpy` IoU | **Marmor IoU** | Cost Reduction |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| **`none`** | 12 | 83.3% | **91.7%** | 53,812 / \$0.100 | **22,453 / \$0.012** | 0.792 | **0.925** | **8.57×** |
| **`low`** | 24 | 83.3% | **100.0%** | 117,688 / \$0.402 | **54,603 / \$0.132** | 0.811 | **0.976** | **3.05×** |
| **`medium`** | 24 | 83.3% | **100.0%** | 178,275 / \$0.693 | **56,488 / \$0.202** | 0.834 | **0.975** | **3.44×** |
| **`high`** | 24 | 83.3% | **95.8%** | 269,423 / \$1.285 | **80,107 / \$0.326** | 0.864 | **0.941** | **3.95×** |

### 3. Full 12-Task Suite Summary (4 Model Families, 144 Trials)

| Metric | Stock Blender 5.3 (`bpy`) | **Marmor (`Marmor-Pipe`)** | Gain |
|---|---:|---:|---:|
| **Pass@1 / Pass@3** | 68.8% / 85.4% | **81.2% / 97.9%** | **+12.5 pp** |
| **Median Code Tokens (`o200k`)** | 644 | **115** | **5.60× shorter** |
| **Mean Volumetric IoU** | 0.8421 | **0.9814** | **+0.1393** |
| **All 12 Canonical Meshes (build + `.glb`)** | ~15,600 ms | **61.2 ms total (`5.1 ms/mesh`)** | **12/12 `WT=ok NM=0`** |
| **Fuzz & Determinism** | — | **11,000 ops in `2.46 s` (`0.22 ms/op`)** | **0 panics · 0 NaNs · byte-identical `.glb`** |

### 4. Agent Workflow & 100-Scene Diverse Stress Matrix (Native + WASM + `trimesh`)

Verified across **100 diverse 3D models & assemblies** spanning `um`/`mm`/`cm`/`in`/`m`/`ft` scales, 1–30 parts, 7 export formats, and 7 render views ([`bench/stress_matrix_100.py`](bench/stress_matrix_100.py)):

| Metric | Baseline (`main`) | **Optimized** | Gain |
|---|---:|---:|---:|
| **Pass & Cross-ISA Parity (Native = WASM = `trimesh`)** | — | **100 / 100 PASS** | `0` failures, `WT=ok NM=0` |
| **Median MCP Tool Turns (100 scenes)** | 6.0 | **1.0** | **5.0× fewer** (fused `eval(out=[])`) |
| **Total MCP Response Tokens (100 scenes)** | 172,711 | **82,510** | **-52.2%** |
| **Large Scenes (`>=10` parts, median tokens)** | 5,531 | **1,922** | **-64.9%** |
| **Incremental Edit (delta-first `observe()`, median)** | 609 tok | **166 tok** | **-77.8%** |
| **Single-Part `inspect(part=...)` (median)** | 637 tok | **110 tok** | **-82.4%** |
| **8-Model CSG Kernel Suite (`perf_bench`, 5-run median)** | 24.11 ms | **15.25 ms** | **1.58× faster** (`subdiv_mug` **2.45×**) |
| **512×512 4-View Studio Render (`render_512px`)** | 4.67 ms | **2.81 ms** | **1.66× faster** (`-39.8%`) |
| **Layer A `marmor lint` (28-model Track D suite)** | — | **0% FPR · 100% Recall** | **0 extra tokens** on clean `--critique` |

Full logs and methodology: [`docs/EXTENDED_BENCHMARK_REPORT.md`](docs/EXTENDED_BENCHMARK_REPORT.md) · [`docs/VERIFICATION_REPORT.md`](docs/VERIFICATION_REPORT.md) · [`bench/results/stress_matrix_100.json`](bench/results/stress_matrix_100.json).

---

## Contributing & Roadmap

Contributions are welcome! Start here:

- **Contributor Guide:** [`CONTRIBUTING.md`](CONTRIBUTING.md) — build/test commands, crate layout, non-negotiable binary/token/manifold budgets, and design-review process.
- **Public Roadmap:** [`ROADMAP.md`](ROADMAP.md) — what works today, planned core improvements, opt-in zero-bloat addons, and companion-app boundaries.
- **Blueprints & RFCs:** [`contribute/`](contribute/README.md) — detailed specs for [`marmor-print`](contribute/marmor-print.md) (3D printing DFM & multi-color `.3mf`), [`marmor-ue`](contribute/marmor-ue.md) (UE5 / OpenUSD), [`craftsmanship`](contribute/craftsmanship.md), and [`retopo`](contribute/retopo.md).

---

## License

GNU General Public License v3.0 or later (`GPL-3.0-or-later`) — see [`LICENSE`](LICENSE).
