<p align="center">
  <a href="https://andreadev3d.github.io/Marmor/"><img src="assets/brand/marmor-hero.jpg" alt="Three models built with Marmor scripts: a rally car, a robot and a circuit board" width="100%" /></a>
</p>

# Marmor

[![npm version](https://img.shields.io/npm/v/marmor-3d?label=npm&color=cb3837)](https://www.npmjs.com/package/marmor-3d)

**3D modelling for AI agents.** An agent writes a short script; Marmor turns it into a solid, textured, animated model, checks it, and hands back pictures and files. One program of 13 to 19 MB, no GPU, no Blender.

**[Gallery and website](https://andreadev3d.github.io/Marmor/)** · [146 materials](docs/reference/materials.md) · [Documentation](docs/README.md) · [npm](https://www.npmjs.com/package/marmor-3d) · [Changelog](CHANGELOG.md)

<sub>Marmor is a modified version of [Forma](https://github.com/wrong-nebula/sculta) by wrong-nebula (upstream is now called Sculta), under the same GPL-3.0-or-later licence. See [NOTICE](NOTICE) for what changed.</sub>

## Try it

No install, on Windows, macOS and Linux:

```bash
npx -y marmor-3d eval --strict --out flange.glb --render flange.png --draw flange.svg <<'EOF'
flange = box(4, 2, 0.4)
  | mat("brushed_steel", color=(0.55, 0.68, 0.85), metallic=0.9, roughness=0.25)
  | cut(cyl(0.5, 1))
  | cut(cyl(0.25, 1), at=[(-1.4,-0.5,0), (-1.4,0.5,0), (1.4,-0.5,0), (1.4,0.5,0)])
section(flange, 0.0)
EOF
```

You get a watertight model, a four-view picture, a drawing with dimensions, and a report short enough for an agent to read:

```text
OK [25.82ms] parts=1 tris=676
- flange: V=330 F=175 WT=ok NM=0 B=0 g=5 vol=2.576 bbox=[-2.00,-1.00,-0.20]..[2.00,1.00,0.20] size=[4.00,2.00,0.40]
```

`tris` is what an engine draws, `WT=ok` means watertight, `NM=0 B=0` no faulty or open edges, `g=5` five holes. With `--strict`, a step that cannot give a closed solid fails with the reason, and nothing changes.

The native program is faster and makes larger textures. Take it from [Releases](https://github.com/AndreaDev3D/Marmor/releases) or build it:

```bash
git clone https://github.com/AndreaDev3D/Marmor.git
cd Marmor
cargo build --release     # target/release/marmor and marmor-mcp
```

## Connect your agent

**Let the agent do it.** Paste this into Claude Code, Codex, Cursor or Antigravity:

```text
Run `curl -fsSL https://raw.githubusercontent.com/AndreaDev3D/Marmor/main/docs/agent-setup.md`, read all of it, and set up Marmor for me.
```

**As an MCP server**, in any client:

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

It has four tools, `eval`, `inspect`, `tx` and `export`, which take about 1,700 tokens of context together. In Claude Code, `/plugin install marmor --marketplace AndreaDev3D/Marmor` adds the server and the skills in one step.

**From a shell**, `marmor spec` prints the language in about 1,150 tokens; `marmor eval`, `inspect`, `lint`, `render` and `draw` do the rest.

**Skills.** A core skill and 25 topics teach what people who model for games and film know: real sizes, triangle budgets, clean topology, UVs, faces, vehicles, engines. `npx -y marmor-3d skills --install` puts them where agents look. They are in [`skills/`](skills).

More for agents: [`AGENTS.md`](AGENTS.md), [`llms.txt`](llms.txt), and a [grammar](grammar/marmor_pipe.gbnf) that keeps local models from making syntax errors.

## What it does

- **Solid modelling.** Primitives, sketches, sweeps, lofts, threads, gears, bevels, shells and booleans, chained with `|`. Edges and faces are picked by name (`vertical`, `top_rim`, `sides`), never by number. [Language](docs/reference/language-and-formats.md)
- **Blender's modelling tools.** Subdivision, modifiers, sculpting, remeshing, UV unwrapping and more: of 206 features compared, 204 are there in full and two in part, with the same defaults. [Comparison](docs/reference/blender-parity.md)
- **Checks.** `lint` finds parts that overlap, float or nearly touch, thin walls and faces that would flicker. `inspect` measures bores, planes and wall thickness. `fit` compares a model with a drawing.
- **Materials and textures.** 146 materials with wear, dirt and rust, decals and lettering, painted in 3D without UVs, then baked into one texture set. [Painting](docs/reference/language-and-formats.md#painting)
- **Game assets.** `game_ready()` makes levels of detail, a collision shape and textures packed for Unity, Unreal, Godot or three.js, and keeps joints, bones, sockets and clips.
- **Animation.** Joints, bones with automatic weights, blend shapes for faces, and clips that move all of them. [Clips](docs/reference/language-and-formats.md#animation-clips)
- **Pictures.** A preview in about 12 ms, photographs with soft light, reflections and glass, `.gif` films and drawings with dimensions, all on the CPU.
- **Files.** Out: `.glb`, `.gltf`, `.usdz`, `.usda`, `.step` (flat faces), `.3mf`, `.stl`, `.obj`, `.svg`, `.png`, `.gif`, and `.blend` with Blender installed. In: `.glb`, `.obj`, `.stl`.

The npm version does the same, with textures up to 2048 px, and without separate texture folders and `.gltf`.

## Measured

| | Headless Blender 5.1 (`bpy`) | **Marmor** | Difference |
|---|---:|---:|---:|
| Start, build a part, export `.glb` (median of 12 parts) | 1,886 ms | **26 ms** | **72× faster** (33× to 96× by part) |
| Install size | 1,020 MB | **13–19 MB** (WASM ~6.8 MB) | **53× smaller** on Windows |
| Peak memory, one part | 189 MiB | **8 MiB** | **24× less** |

<sub>Measured on 17 December 2026 with Marmor 0.4.5 and Blender 5.1.0 on one Windows 11 PC (Intel i7-8700) that was also compiling other code. Every run is a fresh process on both sides; the two programs ran alternately, 24 runs per part each. Sizes are the release builds of 0.8.0: 12.8 MB (macOS, Apple silicon), 14.7 MB (macOS, Intel), 15.8 MB (Linux x86_64), 19.3 MB (Windows).</sub>

### What an agent spends, and what it gets

On 28 December 2026, 18 fresh agents (Claude Opus 5.5 in Claude Code, medium effort) each built one model from the same written brief: a goblet, a wrought-iron chandelier or a gothic throne. Nine used `bpy` in Blender 5.1.0, nine used Marmor 0.8.0. Each could render and correct its work until satisfied. The models were then photographed in the same scene and compared blind.

| Mean of 9 sessions | Blender (`bpy`) | Marmor 0.8.0 |
|---|---:|---:|
| Cost at list prices | $0.70 | $0.66 |
| Weighted tokens (every token by its price, in new input tokens) | 174,000 | 164,000 |
| Output tokens | 19,300 | 12,900 |
| Cache reads | 279,000 | 457,000 |
| Turns | 19 | 25 |
| Time | 3 min 53 s | 2 min 35 s |
| Models with open edges | 1 of 9 | 0 of 9 |
| Models over the limit of 60,000 triangles | 0 of 9 | 1 of 9 |
| **Preferred in the blind comparison** (2 of 36 equal) | **31 of 36** | **3 of 36** |

**In whole sessions the two cost about the same.** Marmor's scripts are shorter, but its agents take more turns and read the manual first, and that uses up what the shorter scripts save. The difference of 6% is within the spread between runs. **The judges, two language models, clearly preferred the Blender models**, mostly because they have more detail.

**From a reference picture, Marmor 0.8.0 is behind.** Four agents per tool built the same furnace from one drawing. Blender cost $0.64 per model, Marmor $1.06, and the judges preferred Blender 13 to 2, with 1 equal. The logs showed faults in Marmor, mainly colours that got lost. With these corrected, a development build cost $0.66 and lost 9 to 6, with 1 equal, on the same object. The corrections come with 0.9.

Pictures of all models, the scripts, the method and its limits: [benchmark report, section 6](docs/EXTENDED_BENCHMARK_REPORT.md#6-whole-agent-sessions-bpy-and-marmor-080-28-december-2026).

An older test by the original author used short tasks: six parts with exact dimensions, at most three API calls each, 12 language models, Forma 0.4. There 79.1% of the tasks passed with `bpy` and 95.5% with the pipe language, which used 2.3 times fewer tokens in all. It has not been repeated on Marmor. All tables and methods: [benchmark report](docs/EXTENDED_BENCHMARK_REPORT.md), [language comparison](docs/PHASE2_LANGUAGE_ABLATION.md), [verification report](docs/VERIFICATION_REPORT.md).

## Use it from JavaScript

```bash
npm install marmor-3d
```

```js
import { evalPipe, exportMesh, renderPng } from "marmor-3d";

const script = `flange = box(4, 2, 0.4) | cut(cyl(0.5, 1))`;
const report = await evalPipe(script, { strict: true });
const glb = await exportMesh(script, "glb");
const png = await renderPng(script, 512);
```

The package has no dependencies and imports nothing from Node at the top level, so it also runs in browsers and on the edge.

## Where it runs

| Environment | Providers / Runtimes | How to Run |
|---|---|---|
| **Edge & Browsers** | Cloudflare Workers, Vercel Edge, Netlify Edge, Deno Deploy, Supabase Edge Functions, Fastly Compute, Chrome/Safari/Firefox | Zero-boilerplate on Cloudflare Workers (`workerd` auto-imports `marmor.wasm`); `marmor-3d/edge` + `marmor-3d/marmor.wasm` (or `fetch()`) everywhere else |
| **Serverless & Containers** | AWS Lambda (`x86_64` & Graviton `aarch64`), ECS/Fargate, App Runner, Cloudflare Containers, Google Cloud Run, Fly.io, Azure, Railway, Render | `npm install marmor-3d` on Node runtimes, static `musl` binary, or the ~17 MB `FROM scratch` [`Dockerfile`](Dockerfile) (`marmor-server`) |
| **Agent VMs & Notebooks** | `boat.dev`, Modal, E2B, Daytona, Google Colab, Kaggle, Codespaces, Gitpod | `npx -y marmor-3d`, `cargo build --release`, or static Linux binary |
| **No-Network Sandboxes** | ChatGPT VM (Code Interpreter / Custom GPTs), air-gapped AWS Lambda & containers | Upload `marmor-sandbox-linux-x86_64.zip` from GitHub Releases (static `marmor` + zero-dep [`sandbox/marmor.py`](sandbox/marmor.py) + `SKILL.md` and `skills/`) |

Code for each: [JavaScript, edge and browsers](docs/how-to/embed-wasm-js.md) · [servers, Docker, Lambda and offline sandboxes](docs/how-to/deploy-http-server.md).

## Documentation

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
| Why it is built the way it is | [Why Marmor exists](docs/explanation/why-marmor.md) · [Architecture](docs/explanation/architecture.md) |

## Contributing

[`CONTRIBUTING.md`](CONTRIBUTING.md) has the build and test commands, the crate layout and the rules on size and clean geometry. [`ROADMAP.md`](ROADMAP.md) says what works and what is planned; larger ideas have a design in [`contribute/`](contribute/README.md).

## Licence

GNU General Public License v3.0 or later (`GPL-3.0-or-later`), see [`LICENSE`](LICENSE).
