# How to connect AI agents (MCP, CLI, GBNF, and Sandboxes)

Use this guide to connect an AI coding agent, cloud VM, or local LLM to Marmor over MCP, shell CLI, grammar-constrained decoding, or an air-gapped sandbox zip.

## Option A: Connect via MCP (recommended for interactive agents)

Marmor exposes a stdio JSON-RPC 2.0 MCP server (`protocolVersion: "2024-11-05"`) with four tools (`eval`, `inspect`, `tx`, `export`) totaling about 1,700 `o200k` tokens.

### Zero-install setup with npm (`marmor-3d-mcp`)

Add the following entry to your MCP client configuration (`.mcp.json` for Claude Code, `.cursor/mcp.json` for Cursor, Antigravity `mcp_config.json`, or Codex MCP config):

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

### Native Rust binary setup (`marmor-mcp`)

If you built the native workspace (`cargo build --release`), point the client at `target/release/marmor-mcp` for lower startup latency (both `marmor-mcp` and `marmor-3d-mcp` support `.blend` export whenever Blender is installed locally):

```json
{
  "mcpServers": {
    "marmor": {
      "command": "/absolute/path/to/marmor/target/release/marmor-mcp"
    }
  }
}
```

### Verify the MCP server over stdio

Send an `initialize` and `tools/list` request to confirm the server responds with all four tools:

```bash
printf '%s\n%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}' \
  | npx -y -p marmor-3d marmor-3d-mcp
```

Expected result: two JSON-RPC response lines where `id: 2` lists `eval`, `inspect`, `tx`, and `export`.

## Token-efficient agent sessions (batching, checkpoints, and progressive topic specs)

1. **Batch complete parts or assemblies into 1–2 `eval` calls** with `{"code": "...", "strict": true}`. Scalar variables persist across MCP `eval` calls (and roll back with `tx`), `def name(p1, p2=default) = expr` and `[expr for i in range(n)]` avoid repetitive code, `_`-prefixed mesh variables (`_tmp = ...`) stay local without polluting `scene.parts`, and `del("name")` removes obsolete parts. If any statement fails or violates watertightness (`WT!=ok`, `NM>0`, `NaN`, or degenerate volume), Marmor automatically rolls back both geometry and scalars.
2. **Use checkpoints selectively.** Because `eval` already auto-rolls back on error, only call `tx` with `{"action": "checkpoint", "tag": "base"}` before genuinely exploratory edits you may want to discard even if they succeed. Revert with `{"action": "rollback", "tag": "base"}` or step back one evaluation with `{"action": "undo"}`.
3. **Load specialized operators on demand** without bloating the base system prompt by calling `inspect` with a `topic` argument:
   - `{"topic": "deform"}`: `solidify`, `deform("bend"|"twist"|"taper"|"curve"|"lattice")`.
   - `{"topic": "curves"}`: `bezier`, `nurbs`, `extrude2d(..., holes=...)`, `sweep`.
   - `{"topic": "uv"}` (alias `"normals"`): `smooth`, `flat`, `unwrap`, `decimate`.
   - `{"topic": "remesh"}`: `remesh`, `bisect`, `knife`, `imprint`, `limited_dissolve`, `dissolve` and clean-up ops, `load`.
   - `{"topic": "scene"}`: multi-part scene export & rendering (`export(..., scene: true)` for `.glb`, `.blend`, `.png`, and `.svg`), `_tmp` locals, and `del("name")`.
   - `{"topic": "painting"}`: `smart_mat`, weathering, `paint`, decals and lettering; `{"topic": "baking"}`: `bake`, `game_ready`, texture files per engine; `{"topic": "materials"}`: image textures in `mat`.
   - Also `"bevel"`, `"surface"`, `"fit"`, `"edit"`, `"modifiers"`, `"topo"`, `"procedural"` and `"attributes"` (`marmor spec --topic <name>` prints the same text).
4. **Preview once and export:** Call `export` with `{"path": "preview.png", "scene": true, "size": 512}` (or `{"path": "blueprint.svg", "scene": true}`) to visually verify all named scene parts together with their materials — no dummy boolean-merged assembly needed — then export the final asset (`{"path": "model.glb"}`, `{"path": "model.blend"}`, or `{"path": "scene.glb", "scene": true}`).

## Option B: Drive Marmor from a shell-capable agent or VM (`boat.dev`, E2B, Modal)

Agents with terminal access (Claude Code, Codex, `boat.dev`, E2B, Modal, Daytona) can use Marmor with no MCP configuration:

1. [Install the agent skills](#install-the-agent-skills), so the agent knows the language and the workflow.
2. Instruct the agent to fetch the compiled language reference once with `npx marmor-3d spec` (or `marmor spec` natively) and run every script through `eval --strict`.
3. Inspect the exit code in automation: `0` means valid geometry, `3` means strict invariant failure (`WT!=ok` or `NM>0`).

## Install the agent skills

Skills are short guides that an agent loads when a task needs them. They work with or without MCP. Marmor has a core skill and 21 topics:

| Skill | Teaches |
|---|---|
| [`marmor`](../../SKILL.md) | Interface, language, rules for every model, index of the others |
| [`marmor-modeling`](../../skills/marmor-modeling/SKILL.md) | Shapes, booleans, housings, panels, fits, fast scripts |
| [`marmor-organic`](../../skills/marmor-organic/SKILL.md) | The workflow for trees, plants, rocks and creatures: block out, sculpt, quads, bake |
| [`marmor-reference`](../../skills/marmor-reference/SKILL.md) | Building from a picture and measuring the match |
| [`marmor-topology`](../../skills/marmor-topology/SKILL.md) | Quads, edge loops, retopology, clean-up after booleans |
| [`marmor-uv`](../../skills/marmor-uv/SKILL.md) | Unwrapping, and fitting a supplied texture, label or atlas |
| [`marmor-texturing`](../../skills/marmor-texturing/SKILL.md) | Paint, wear, lettering, baking |
| [`marmor-environments`](../../skills/marmor-environments/SKILL.md) | Buildings and terrain that stay sharp up close, trim sheets, modular kits |
| [`marmor-game-assets`](../../skills/marmor-game-assets/SKILL.md) | LODs, collision, moving parts, vehicles, engine import |
| [`marmor-hard-surface`](../../skills/marmor-hard-surface/SKILL.md) | Bevel widths, shading, panel lines, screws, seams, how real parts are made |
| [`marmor-vehicles`](../../skills/marmor-vehicles/SKILL.md) | Cars, motorbikes, tracks, aircraft: hard points, suspension, skin, what must be separate |
| [`marmor-weapons-props`](../../skills/marmor-weapons-props/SKILL.md) | Tools, weapons and things in the hand: real sizes, pivots and travel, first person, wear |
| [`marmor-characters`](../../skills/marmor-characters/SKILL.md) | Proportions, loops at the joints, bones and names, clothes, hands, faces, robots |
| [`marmor-faces`](../../skills/marmor-faces/SKILL.md) | Blinks, speech, expressions: shape keys, names for face tracking, lip sync timing |
| [`marmor-hair`](../../skills/marmor-hair/SKILL.md) | Hair from cards that reads as hair, not as leaves or a helmet: strand pictures, roots, layers, levels |
| [`marmor-facial-hair`](../../skills/marmor-facial-hair/SKILL.md) | Brows, lashes, stubble, moustaches and beards that move with the face |
| [`marmor-materials`](../../skills/marmor-materials/SKILL.md) | The 146 materials, measured colours, true sizes, glass, coats, look development |
| [`marmor-rendering`](../../skills/marmor-rendering/SKILL.md) | Photographs: light, lens, studio, focus, the set of pictures a client expects |
| [`marmor-animation`](../../skills/marmor-animation/SKILL.md) | Doors and machines, walk cycles, idles, timing and weight, loops, GIF films, clips in each engine |
| [`marmor-modular-kits`](../../skills/marmor-modular-kits/SKILL.md) | Grids, wall and pivot rules, stairs, façades, pipes, repetition |
| [`marmor-film-assets`](../../skills/marmor-film-assets/SKILL.md) | Subdivision, UDIM tiles, look development, instancing, hand-over to film tools |
| [`marmor-engines`](../../skills/marmor-engines/SKILL.md) | Axes, units, LODs, collision and materials in Unity, Unreal, Godot, three.js, Roblox |
| [`marmor-performance`](../../skills/marmor-performance/SKILL.md) | Triangles, textures, memory, draw calls and bones per platform; fast scripts |

| Agent | Install |
|---|---|
| Any, in the project folder | `npx -y marmor-3d skills --install` (or `marmor skills --install`); add a folder to choose where |
| Claude Code, as a plugin with the MCP server | `/plugin install marmor --marketplace AndreaDev3D/Marmor` (before Claude Code 2.1.275: `/plugin marketplace add AndreaDev3D/Marmor`, then `/plugin install marmor@marmor`) |
| Any, with the `skills` installer | `npx skills add AndreaDev3D/Marmor --full-depth` (without `--full-depth` it finds only the core skill) |
| No installation | The agent reads one with `marmor skills uv` or `npx -y marmor-3d skills uv` |

## Option C: Air-gapped / no-network sandboxes (ChatGPT VM & Custom GPTs)

In offline containers without outbound internet (such as ChatGPT Code Interpreter), upload `marmor-sandbox-linux-x86_64.zip` from GitHub Releases (contains static `musl` `marmor`, zero-dep [`sandbox/marmor.py`](../../sandbox/marmor.py), `SKILL.md` and the topic skills in `skills/`):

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

`sandbox/marmor.py` automatically copies the binary out of `noexec` mounts (such as `/mnt/data`) to `/tmp/marmor` with `chmod 0755`.

## Option D: Constrain local LLMs with the GBNF grammar

For `llama.cpp`, `vLLM`, or `XGrammar`, export the embedded `Marmor-Pipe` grammar directly from the CLI:

```bash
npx marmor-3d spec --gbnf > marmor_pipe.gbnf
```

Pass `marmor_pipe.gbnf` to your local sampler (for example `--grammar-file marmor_pipe.gbnf` in `llama-cli` / `llama-server`) so the model emits syntactically valid `Marmor-Pipe` statements on every generation.

## Related references

- [Reference: MCP, JS/TS, and HTTP APIs](../reference/apis.md)
- [Reference: Language, units, and formats](../reference/language-and-formats.md)
