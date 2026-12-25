# Set up Marmor for the person you work with

You are a coding agent with a shell, and the person is in this chat. Marmor is a pure-Rust (11–17 MB native / ~6.1 MB WASM) headless 3D polyhedral modeling engine with strict watertightness verification, a minimal 4-tool MCP server (~1,700 `o200k` tokens), and a zero-GPU studio preview renderer. Follow these steps in order, and run each **Check** before moving on.

**Check you have all of it.** This file has six numbered steps, and its last line is `End of setup file.` If you see fewer steps or no such line, you were given a summary or a truncated copy. Do not start. Fetch the exact file with `curl -fsSL https://raw.githubusercontent.com/AndreaDev3D/Marmor/main/docs/agent-setup.md` and read all of it.

## Rules for you

- Never modify shell profiles (`~/.zshrc`, `~/.bashrc`, `~/.profile`) or agent/IDE config files (`~/.claude.json`, `~/.cursor/mcp.json`, `~/.codex/config.toml`, etc.) without asking the person first and showing the exact change.
- Never silently install system toolchains (Homebrew, Node.js, Rust/Cargo). Check what is already installed first and ask before installing anything.
- Do not rely on `cd` persisting between shell calls; pass explicit paths or chain commands inside a single shell invocation.
- Never pass `--no-strict` or work around a failed invariant check to make a smoke test pass. On an error, stop that step and show the person the exact command output.
- Write smoke-test artifacts into `/tmp/marmor-setup-check` rather than polluting the person's project directory, and clean them up when asked.
- If a step waits on the person (for example, restarting their MCP client), complete any independent steps first and list what is waiting in your final summary.

---

## 1. Ask the person, all at once

Ask these four questions together (some chat UIs cap multi-question prompts at four):

1. **Install mode:** Zero-install npm WASM (`npx -y marmor-3d`, ~6.1 MB, works immediately with Node 18+) or native Rust release build (11–17 MB binary with `--profile static-release`, supports local filesystem `load()` and `marmor inspect`)?
2. **Integration:** MCP server (`marmor-mcp` / `marmor-3d-mcp`), shell CLI (`marmor` / `marmor-3d`), or both?
3. **Client configuration** (if using MCP or Agent Skills): Which client should be configured — Claude Code, Cursor, Codex, Antigravity, or print the config snippet only without editing files?
4. **Default model unit:** `mm` (recommended for 3D printing and mechanical CAD) or `m` (default for glTF / web / game engines)?

---

## 2. Check what is already installed

Run a non-mutating check for existing Marmor binaries and runtimes:

```sh
command -v marmor && marmor --version || true
command -v node && node -v || true
command -v cargo && cargo --version || true
```

**Check:**
- If `marmor` is already installed, report its version and path and ask whether to keep it or rebuild.
- For **npm WASM**, confirm Node.js is `v18.0.0` or newer. If Node is missing or too old, tell the person and ask before installing or switching to the native Rust build.
- For **native Rust**, confirm `cargo` and `git` are installed. If Cargo is missing, offer the npm WASM path or ask before installing Rust (`rustup`).

---

## 3. Install or build Marmor

### Path A — Zero-install npm WASM (`marmor-3d`)

No global install is required. Verify that `npx` can resolve and run `marmor-3d`:

```sh
npx -y marmor-3d --version
```

**Check:** Prints `marmor <version>` (for example `marmor 0.7.0`).

If the person wants a persistent local CLI without `npx` startup overhead, ask before running `npm install -g marmor-3d`.

### Path B — Native Rust release build (`marmor` + `marmor-mcp`)

Ask the person where to clone the repo (suggest `~/src/marmor`). If that directory already exists, ask before touching or updating it.

```sh
git clone https://github.com/AndreaDev3D/Marmor.git ~/src/marmor
cd ~/src/marmor && cargo build --release
```

Record the absolute paths to both binaries (`~/src/marmor/target/release/marmor` and `~/src/marmor/target/release/marmor-mcp`) and use those full paths in all later steps unless the person asks to symlink them onto `PATH`.

**Check:**

```sh
~/src/marmor/target/release/marmor --version
~/src/marmor/target/release/marmor spec | head -n 3
```

Prints `marmor <version>` and the `Marmor-Pipe` header.

---

## 4. Wire up the MCP server (if requested)

Marmor's MCP server exposes **4 tools** (`eval`, `inspect`, `tx`, `export`) in under 800 tokens.

Choose the command matching Step 3:
- **Path A (npm WASM):** command `"npx"`, args `["-y", "-p", "marmor-3d", "marmor-3d-mcp"]`
- **Path B (native binary):** command `"/absolute/path/to/marmor-mcp"`, args `[]`

Before editing any config file, show the exact snippet to the person and wait for approval:

- **Generic MCP JSON** (Cursor `.cursor/mcp.json` or `~/.cursor/mcp.json`, Antigravity, Windsurf, Claude Desktop):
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
- **Claude Code CLI** (ask before running):
  ```sh
  claude mcp add marmor -- npx -y -p marmor-3d marmor-3d-mcp
  ```
- **Codex (`~/.codex/config.toml`)** (ask before editing):
  ```toml
  [mcp_servers.marmor]
  command = "npx"
  args = ["-y", "-p", "marmor-3d", "marmor-3d-mcp"]
  ```

**Check:** Probe the MCP stdio server directly without touching the person's IDE (replace `npx -y -p marmor-3d marmor-3d-mcp` with the native `marmor-mcp` path for Path B):

```sh
printf '%s\n%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}' \
  | npx -y -p marmor-3d marmor-3d-mcp
```

Confirm the second JSON line lists all 4 tools: `eval`, `inspect`, `tx`, and `export`. Tell the person if their MCP client needs a reload/restart to pick up the new server.

---

## 5. Install the Agent Skills (optional)

Marmor ships nine Agent Skills: a core one (`marmor`) and one each for modeling, organic shapes, reference pictures, topology, UVs, texturing, environments and game assets. The agent loads only the ones a task needs. Ask the person whether they want them installed:

- **Project-local:** `.claude/skills/` when the project has a `.claude` folder, otherwise `.agents/skills/`
- **User-global:** `~/.claude/skills` or `~/.agents/skills` (requires explicit approval since it is outside the workspace)

Install with either program:

```sh
npx -y marmor-3d skills --install      # Path A
marmor skills --install                # Path B
marmor skills --install ~/.agents/skills   # another folder
```

It writes `<folder>/<skill>/SKILL.md` for each skill, replaces older versions of the same files and touches nothing else.

**Check:** `marmor skills` (or `npx -y marmor-3d skills`) lists nine skills, and `head -n 2 .agents/skills/marmor-uv/SKILL.md` shows `name: marmor-uv`. Agents find new skills when a new session starts.

---

## 6. Run a verified end-to-end smoke test

Run a strict flanged-plate build, cross-section query, geometric feature compilation, GLB export, 4-view studio PNG render, and SVG blueprint into `/tmp/marmor-setup-check`.

Substitute `<MARMOR_CMD>` with either `npx -y marmor-3d` (Path A) or `~/src/marmor/target/release/marmor` (Path B). Use `units("mm")` if the person picked millimeters in Step 1 (scaling dimensions by 10x or keeping meters as below):

```sh
mkdir -p /tmp/marmor-setup-check
<MARMOR_CMD> eval --strict \
  --out /tmp/marmor-setup-check/flange.glb \
  --render /tmp/marmor-setup-check/flange.png \
  --draw /tmp/marmor-setup-check/flange.svg <<'EOF'
flange = box(4, 2, 0.4)
  | mat("steel", color=(0.55, 0.68, 0.85), metallic=0.9, roughness=0.25)
  | cut(cyl(0.5, 1))
  | cut(cyl(0.25, 1), at=[(-1.4,-0.5,0), (-1.4,0.5,0), (1.4,-0.5,0), (1.4,0.5,0)])
section(flange, 0.0)
features(flange)
EOF
```

If on Path B (native CLI), also verify direct mesh feature inspection on the exported `.glb`:

```sh
~/src/marmor/target/release/marmor inspect /tmp/marmor-setup-check/flange.glb
```

**Check:**
1. Exit code is `0` and stdout contains `WT=ok`, `NM=0`, `B=0`, `g=5`, `loops=6`, `planes(6):`, and `cylinders(5):`.
2. `ls -lh /tmp/marmor-setup-check/flange.{glb,png,svg}` shows three non-empty files.
3. Report to the person: installed mode/version, configured MCP/Skill paths, smoke-test verification results, and any remaining action waiting on them (such as reloading their IDE). Offer to delete `/tmp/marmor-setup-check` once they have inspected the preview.

End of setup file.
