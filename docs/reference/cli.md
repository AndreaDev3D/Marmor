# CLI reference (marmor and marmor-3d)

Marmor ships two command-line executables backed by the same `marmor-lang` and `marmor-core` crates (`v0.8.0`):

- `marmor`: native Rust binary compiled from `crates/marmor-cli/src/main.rs`.
- `marmor-3d` (alias `marmor` inside the npm package): Node.js (`>=18.0.0`) WebAssembly wrapper at `bin/marmor.mjs`.

## Subcommands

| Subcommand | Native `marmor` | WASM `marmor-3d` | Description |
| --- | --- | --- | --- |
| `eval` | Yes | Yes | Evaluate a script from a file path or stdin (`-` or omitted), print observation, and optionally export mesh, PNG, or SVG. |
| `lint` | Yes | Yes | Evaluate a script and run deterministic Layer A craftsmanship lint + pairwise assembly contact graph. |
| `render` | Yes | Yes | Evaluate a script and render a software PNG preview (`--out preview.png` required; pass `--scene` for all parts). |
| `draw` | Yes | Yes | Evaluate a script and generate a 3-view orthographic SVG blueprint (`--out blueprint.svg` required; pass `--scene` for all parts). |
| `cache [--clear]` | Yes | No | Show or delete the bakes kept for the next run. See [kept bakes](#kept-bakes). |
| `spec` | Yes | Yes | Print the compiled `Marmor-Pipe` or `Marmor-DSL` specification, a progressive `--topic` spec, or the `--gbnf` grammar. |
| `skills [NAME]` | Yes | Yes | List the guides for AI agents, print one (`skills uv`), or copy all with `skills --install [DIR]` (default `.claude/skills` if the folder has a `.claude`, else `.agents/skills`). |
| `mcp` | Separate binary (`marmor-mcp`) | Yes (`marmor-3d mcp` / `marmor-3d-mcp`) | Start the stdio JSON-RPC 2.0 MCP server. |
| `version` / `--version` / `-V` | Yes | Yes | Print the CLI version string (`marmor 0.8.0`). |
| `help` / `--help` / `-h` | Yes | Yes | Print usage summary. |

## `eval` options

| Flag | Default | Native `marmor` | WASM `marmor-3d` | Behavior |
| --- | --- | --- | --- | --- |
| `--dialect`, `-d <pipe\|compact>` | `pipe` | Yes | Yes | Select `Marmor-Pipe` (`pipe`) or `Marmor-DSL` (`compact`). |
| `--unit`, `-u <m\|cm\|mm\|um\|in\|ft>` | `m` | Yes | Yes | Set initial scene model unit before evaluating script. |
| `--strict` | Enabled | Yes | Yes | Enforce watertightness, zero non-manifold edges, finite vertices, and non-degenerate volume. |
| `--no-strict` | Disabled | Yes | Yes | Disable strict invariant rejection and exit code `3`. |
| `--critique` | Disabled | Yes | Yes | Append deterministic craftsmanship lint & assembly contact diagnostics: up to four findings of each kind, and a count of the rest (`marmor lint` lists all). Parts that touch nothing (`FLOATING_PART`) are named with `--scene` also without this flag. |
| `--no-cache` | Disabled | Yes | No | Bake again, even if the same bake was kept from an earlier run. See [kept bakes](#kept-bakes). |
| `--draft` | Disabled | Yes | Yes | Trial build: every baked texture at 512 px (larger only where the UV islands do not fit), one sample per pixel, few shadow rays. The script stays as it is; leave the flag out for the files you deliver. |
| `--timings` | Disabled | Yes | No | Print the slowest lines and operations of the script to stderr. |
| `--json` | Disabled | Yes | Yes | Print full `Observation` JSON to stdout instead of compact text. |
| `--scene` | Disabled | Yes | Yes | Export/render/draw ALL named parts together (`.glb`/`.gltf`/`.usdz`/`.usda`/`.blend` nodes, multi-object `.obj`/`.3mf`, multi-solid `.step`, combined `.stl`, and full-scene `.png`/`.gif`/`.svg`). Without `--scene`, only the last-modified part exports (a stderr `NOTE:` warns when `parts > 1`). |
| `--out`, `-o <path>` | None | Yes | Yes | Export mesh (`.glb`, `.gltf` with its images as files, `.usdz`, `.usda`, `.obj`, `.stl`, `.3mf`, `.step`, `.blend` via Blender bridge). |
| `--render <path.png>` | None | Yes | Yes | Render PNG preview alongside `eval`. A `.gif` path makes a [film](language-and-formats.md#films): a clip with `--view iso@open`, else one turn of the model. |
| `--view <view>` | `quad` | Yes | Yes | Camera view for `--render` / `render`: `quad`, `front`, `back`, `right`, `left`, `top`, `iso`. Add `+wire` (mesh over the picture), `+tris`, `+clay`, `+rig` (bones, joints, [sockets](language-and-formats.md#sockets)) or `+density[=512]`, for example `iso+wire`; or `+photo[=samples]` with `+light=` and `+exposure=` for a [photograph](language-and-formats.md#photographs). Add `@clip:seconds` for the pose of an animation clip, or `@clip` for four moments of it, for example `iso@open:0.8`. |
| `--size <px>` | `512` | Yes | Yes | Output PNG dimension in pixels (`quad` renders 4-view preview at `size`). |
| `--eye X,Y,Z`, `--look X,Y,Z`, `--fov <deg>` | None, None, `60` | Yes | No | First-person camera for `render`, with `--size WxH` and `--mode shaded\|photo\|wire\|tris\|clay\|density\|blur`; `--fstop 2.8` gives a photo a shallow focus on the point looked at. See [Wireframe, density and first-person pictures](language-and-formats.md#wireframe-density-and-first-person-pictures). |
| `--draw <path.svg>` | None | Yes | Yes | Emit 3-view orthographic SVG engineering drawing. |
| `[file\|-]` | stdin | Yes | Yes | Script file path; reads stdin when omitted or `-`. |

## Kept bakes

A bake that takes more than a moment is kept on disk. When the script runs again for another view, another file or a change in another part, the finished textures are read back instead of made again. This holds for `bake()`, `game_ready()` and `tile_sheet()`, in the native `marmor` and `marmor-mcp`.

- A result is found by a hash of everything it depends on: shapes, paint, images, settings and the program itself. Change any of it and it bakes again; nothing can be out of date.
- When only the paint changes, the shadow rays are kept and the rest is painted anew.
- The folder is `%LOCALAPPDATA%\marmor` on Windows, `~/Library/Caches/marmor` on macOS and `~/.cache/marmor` on Linux. It holds at most 2 GB; what was unused for longest goes first.
- `marmor cache` shows its size, `marmor cache --clear` empties it, `--no-cache` ignores it once. `MARMOR_CACHE=off` switches it off, `MARMOR_CACHE=<folder>` moves it. `--no-fs` neither reads nor writes it.

## `render`, `draw`, and `spec` options

### `render`

- Native: `marmor render [--dialect pipe|compact] [--unit m|cm|mm|um|in|ft] [--scene] [--view quad|front|back|right|left|top|iso] [--size 512] --out preview.png [file|-]`
- WASM: `marmor-3d render [--dialect pipe|compact] [--unit m|cm|mm|um|in|ft] [--scene] [--view quad|front|back|right|left|top|iso] [--size 512] --out preview.png [file|-]`
- The answer is the picture: the report is its first line plus what is wrong or was asked for. `eval` lists the parts. From 13 parts on that list leaves out the face tags of sound parts; `inspect(part="name")` in MCP shows them for one part.
- The native command also takes a finished model instead of a script, `marmor render crate.glb --view quad --out look.png`, and so do `eval`, `draw` and `lint` (`.glb`, `.obj` and `.stl`). Each mesh of a `.glb` is a part with the name it has in the file, so `lint` tells which of them touch. Such a file is only looked at: `--strict` makes a broken mesh in it an error (exit code 3). The WASM command opens a model as one part.

### `draw`

- Native: `marmor draw [--dialect pipe|compact] [--unit m|cm|mm|um|in|ft] [--scene] --out blueprint.svg [file|-]`
- WASM: `marmor-3d draw [--dialect pipe|compact] [--unit m|cm|mm|um|in|ft] [--scene] --out blueprint.svg [file|-]`

### `spec`

- Both CLIs: `spec [--dialect pipe|compact] [--topic <bevel|deform|curves|uv|remesh|scene|surface|fit|edit|modifiers|topo|procedural|sculpt|attributes|materials|painting|baking|tiling|materials_list>] [--gbnf]` (also accepts topic as a positional argument, e.g. `marmor spec deform`).

## Exit codes

| Code | Meaning |
| --- | --- |
| `0` | Evaluation and all requested exports/renders succeeded. |
| `1` | Script syntax/evaluation error, export error, or file I/O error. |
| `2` | Invalid CLI argument, missing required flag value, or unknown subcommand. |
| `3` | Strict manifold/invariant check failed (`--strict` auto-rollback or `obs.ok == false`, e.g. `WT!=ok`, `NM>0`, self-intersection). |

## Environment variables

| Variable | Surface | Default | Effect |
| --- | --- | --- | --- |
| `BLENDER_BIN` | Native `marmor`/`marmor-mcp` and Node `marmor-3d`/`marmor-3d-mcp` | `blender` on `PATH` (or macOS `/Applications/Blender.app/Contents/MacOS/Blender`) | Path to local Blender binary invoked when exporting `.blend`. |
| `MARMOR_BIN` | `sandbox/marmor.py` | Auto-discovered | Explicit path to static `marmor` binary in air-gapped Python sandboxes. |

## Native vs WASM parity matrix

| Capability | Native `marmor` | WASM `marmor-3d` | Notes |
| --- | --- | --- | --- |
| `Marmor-Pipe` and `Marmor-DSL` evaluation | Yes | Yes | Identical `marmor-lang` and `marmor-core` code. |
| In-script `units("mm")` declaration | Yes | Yes | Portable across every runtime surface. |
| CLI `--unit` / `-u` flag | Yes | Yes | Sets initial unit before evaluating the script. |
| CLI `--view` single-angle PNG flag | Yes | Yes | Both CLIs support `quad`, `front`, `back`, `right`, `left`, `top`, `iso`. |
| `.glb`, `.usdz`, `.usda`, `.step`, `.3mf`, `.stl`, `.obj`, `.png`, `.gif`, `.svg` | Yes | Yes | Identical exporters and software rasterizer. |
| `.gltf` with separate files | Yes | No | Several files: only the native program and `marmor-mcp` write them. |
| `.blend` stock-Blender bridge export | Yes | Yes (Node CLI/MCP) | Uses local Blender (`BLENDER_BIN` or `blender` on `PATH`). |
| Built-in `mcp` subcommand | Separate binary (`marmor-mcp`) | Yes (`marmor-3d mcp`) | Native builds separate `marmor` and `marmor-mcp` binaries. |
