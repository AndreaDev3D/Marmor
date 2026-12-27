# Contributing to Marmor

Contributions are very welcome! Check [`ROADMAP.md`](ROADMAP.md) or the blueprints in [`contribute/`](contribute/README.md) to see what's planned.

*(If you're an AI agent, see [`AGENTS.md`](AGENTS.md) and [`SKILL.md`](SKILL.md).)*

## Build & Test

```bash
cargo test                # core unit, integration & fuzz-invariant tests
cargo build --release     # native CLI + MCP binaries
npm run build:wasm && npm test   # WASM bundle + npm smoke tests (runs every recipe of every skill)
cargo check --target wasm32-unknown-unknown -p marmor-wasm   # quick: does it still compile for the browser?
```

Run the last line after every change to `marmor-core` or `marmor-lang`. The browser build has no files, processes or threads, so functions marked `#[cfg(not(target_arch = "wasm32"))]` are missing there, and `cargo test` cannot notice a call to one.

Optional crates (excluded from `default-members`): `cargo build --release -p marmor-server`.

## Repo Layout

- `crates/marmor-core` — mesh kernel, booleans, ops, UVs, spatial queries, preview renderer, import/export
- `crates/marmor-lang` — `Marmor-Pipe` DSL, parser, evaluator, GBNF grammar
- `crates/marmor-cli` / `marmor-mcp` / `marmor-wasm` — CLI, stdio MCP server, and `marmor-3d` WASM package
- `crates/marmor-server` — opt-in headless HTTP worker
- `contribute/` — blueprints and notes for upcoming features and addons

## Four Rules to Keep in Mind

1. **Pure Rust, few dependencies:** no GPU, no Python and no system libraries at run time. The same script must give the same bytes on every platform, native and WASM: use `fmath` instead of the `std` float functions (clippy enforces it).
2. **Keep MCP compact:** four tools with short descriptions. Detail goes in a topic (`marmor spec --topic ...`) or a skill, which agents load only when they need it.
3. **Strict watertightness by default:** `--strict` must reject non-manifold, open-boundary, inverted-winding, `NaN`, or zero-volume results and roll back cleanly.
4. **Large extras live in opt-in crates:** 3D-print checks, the HTTP worker and similar go in their own workspace crate, excluded from `default-members`. Materials, baking, rigging, clips and photographs are part of the core.

## Sending Changes

- **Bug fix or small improvement?** Just open a PR with a test covering the change.
- **Big new feature, op, or addon crate?** Open a quick GitHub Issue first so we agree on the shape before you spend time building it.
- License: `GPL-3.0-or-later` ([`LICENSE`](LICENSE)).
