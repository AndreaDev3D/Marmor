# MCP, JS/TS/Edge, and HTTP API reference

Exact interface contracts verified against `AndreaDev3D/Marmor` `v0.8.0` (`crates/marmor-mcp/src/main.rs`, `bin/marmor-mcp.mjs`, `lib/edge.mjs`, `lib/workerd.mjs`, `lib/index.mjs`, `lib/index.d.ts`, and `crates/marmor-server/src/main.rs`).

## MCP stdio JSON-RPC 2.0 API

- **Executables**: native `marmor-mcp` (`crates/marmor-mcp`) or npm WASM `marmor-3d-mcp` / `marmor-3d mcp` (`bin/marmor-mcp.mjs`).
- **Transport**: newline-delimited JSON-RPC 2.0 over stdin/stdout.
- **Protocol version**: `"2024-11-05"`.
- **Server identity**: `{ "name": "marmor-mcp", "version": "0.8.0" }`.
- **Supported methods**: `initialize`, `ping`, `tools/list`, `tools/call`.
- **Token footprint**: about 1,700 `o200k` tokens across all 4 tool definitions (native `tools/list`, compact JSON; the language spec `marmor spec` is about 1,150). The former `< 800` ceiling no longer holds since the topic list and options grew.

### MCP tools

| Tool | Arguments | Defaults / behavior |
| --- | --- | --- |
| `eval` | `{ code: string, strict?: boolean, draft?: boolean }` | `strict` defaults to `true`; `draft` keeps every baked texture at 512 px or less, for trials. Executes `Marmor-Pipe` transactionally with auto-rollback on error or strict invariant failure. Scalar variables persist across calls (and roll back with `tx`); `_`-prefixed mesh vars stay local. Embeds `SPEC_PIPE` in the tool description. |
| `inspect` | `{ topic?: "bevel" \| "deform" \| "curves" \| "uv" \| "remesh" \| "scene" \| "surface" \| "fit" \| "edit" \| "modifiers" \| "topo" \| "procedural" \| "sculpt" \| "attributes"\| "materials"\| "painting"\| "baking"\| "tiling"\| "materials_list"|"painting"\| "baking"\| "tiling"\| "materials_list" }` | With no `topic`, returns compact scene state, invariants, and tags. With `topic`, returns the domain specification for that topic. |
| `tx` | `{ action: "checkpoint" \| "rollback" \| "undo" \| "reset", tag?: string }` | `tag` defaults to `"default"`. Mutates or restores O(1) `Arc<PolyMesh>` scene snapshots (including scalar variables and `Scene.unit`). |
| `export` | `{ path: string, part?: string, scene?: boolean, size?: integer }` | Writes `.glb`, `.gltf` (native only), `.usdz`, `.usda`, `.step`, `.3mf`, `.stl`, `.obj`, `.svg`, `.blend` (via local Blender bridge), `.png` (`size` defaults to `512`), or `.gif` (a [film](language-and-formats.md#films) of a clip or of one turn). When `scene: true`, exports or renders all named parts together. |

## JavaScript / TypeScript / Edge WASM API (`marmor-3d`)

Zero runtime dependencies and zero top-level `node:*` imports.

### Package entry points (`package.json` `exports`)

| Import / Condition | Target | Behavior |
| --- | --- | --- |
| `"marmor-3d"` (`workerd`) | `lib/workerd.mjs` | Zero-boilerplate Cloudflare Workers entry; statically imports `../wasm/marmor.wasm`. |
| `"marmor-3d"` (`edge-light`, `fastly`, `browser`) or `"marmor-3d/edge"` | `lib/edge.mjs` | Pure Web-standard loader (zero `node:*` references); accepts `WebAssembly.Module`, `Response`, `Uint8Array`, or URL. |
| `"marmor-3d"` (`node`, `default`) | `lib/index.mjs` | Universal entry with lazy local-file loader for Node.js (`>=18`), Bun, and Deno. |
| `"marmor-3d/marmor.wasm"` / `"marmor-3d/wasm"` | `wasm/marmor.wasm` | Prebuilt `wasm32-unknown-unknown` module (`lib/wasm.d.ts` typed as `WebAssembly.Module`). |

### Top-level functions

| Function | Signature | Return type |
| --- | --- | --- |
| `loadMarmor` | `loadMarmor(wasmSource?: WasmSource, opts?: LoadMarmorOptions)` | `Promise<MarmorEngine>` |
| `evalPipe` | `evalPipe(code: string, opts?: EvalOptions)` | `Promise<MarmorObservation>` |
| `exportMesh` | `exportMesh(code: string, format?: "glb" \| "step" \| "stp" \| "3mf" \| "stl" \| "obj" \| "svg" \| "png" \| "gif", opts?: ExportOptions)` | `Promise<Uint8Array>` |
| `renderPng` | `renderPng(code: string, size?: number, opts?: ExportOptions)` | `Promise<Uint8Array>` |
| `drawSvg` | `drawSvg(code: string, opts?: ExportOptions)` | `Promise<string>` |
| `getSpec` | `getSpec(opts?: SpecOptions)` | `Promise<string>` |
| `getSpecTopic` | `getSpecTopic(topic: string, opts?: TopicOptions)` | `Promise<string>` |

### Exported TypeScript types (`lib/index.d.ts`)

- `WasmSource`: `WebAssembly.Module | WebAssembly.Instance | MarmorEngine | ArrayBuffer | ArrayBufferView | Response | URL | string` (or a `Promise` resolving to any of those).
- `LoadMarmorOptions`: `{ fresh?: boolean }` (`fresh: true` creates a new `WebAssembly.Instance` instead of reusing the cached engine).
- `SessionEvalOptions`: `{ dialect?: MarmorDialect; strict?: boolean; draft?: boolean; unit?: MarmorUnit | string }` (`strict` defaults to `true`, `dialect` defaults to `"pipe"`).
- `EvalOptions extends SessionEvalOptions`: adds `{ wasm?: WasmSource }`.
- `ExportOptions extends EvalOptions`: adds `{ part?: string; size?: number }`.
- `EngineSpecOptions`: `{ dialect?: MarmorDialect; gbnf?: boolean }`; `SpecOptions extends EngineSpecOptions` adds `{ wasm?: WasmSource }`.
- `TopicOptions`: `{ wasm?: WasmSource }`.
- `MarmorObservation`: `{ ok: boolean; elapsed_ms: number; parts: Record<string, MarmorInvariants>; diff: string; warnings: string[]; text: string }`.
- `MarmorInvariants`: `{ verts, edges, faces, tris, watertight, non_manifold_edges, boundary_edges, euler, genus, consistent_winding, degenerate_faces, nan_verts, components, signed_volume, volume, surface_area, bbox_min, bbox_max, size, tags }`.

### `MarmorEngine`, `MarmorSession`, and isolate trap recovery

- `engine.spec(opts?: EngineSpecOptions): string`: returns the compiled language specification or GBNF grammar.
- `engine.specTopic(topic: string): string`: returns the domain specification for `"bevel"`, `"deform"`, `"curves"`, `"uv"`, `"remesh"`, `"scene"`, `"surface"`, `"fit"`, `"edit"`, `"modifiers"`, `"topo"`, `"procedural"`, `"sculpt"`, `"attributes"`, `"materials"`, `"painting"`, `"baking"`, `"tiling"`, or `"materials_list"` (aliases such as `"normals"` for `"uv"` are accepted too).
- `engine.createSession(): MarmorSession`: allocates a stateful WASM scene session.
- `session.setUnit(unit: MarmorUnit | string): string`: sets the session model unit (`m|cm|mm|um|in|ft`).
- `session.eval(code: string, opts?: SessionEvalOptions): MarmorObservation`: evaluates code against the persistent scene.
- `session.inspect(): MarmorObservation`: returns the current scene observation without mutating state.
- `session.tx(action: "checkpoint" | "rollback" | "undo" | "reset", tag?: string): string`: manages O(1) scene snapshots.
- `session.exportBytes(format, opts?: { part?: string; size?: number }): Uint8Array`: exports a single part or visual render.
- `session.exportSceneBytes(): Uint8Array`: exports all named parts as a multi-node `.glb` scene graph.
- `session.invariants(part?: string): MarmorInvariants`: returns structured invariants for the specified or last-modified part.
- `session.free(): void`: releases the WASM-allocated session handle.
- **Trap recovery:** If any WASM call throws `WebAssembly.RuntimeError` (e.g. out-of-memory), `MarmorEngine` automatically evicts itself from internal caches so subsequent calls instantiate a clean `WebAssembly.Instance`.

## `marmor-server` HTTP/1.1 API (opt-in crate)

Binary built with `cargo build --profile static-release -p marmor-server` (excluded from `default-members`).

### Configuration

| CLI flag | Environment variable | Default | Constraints |
| --- | --- | --- | --- |
| `--bind`, `-b` | `MARMOR_BIND` | `127.0.0.1:8080` (`Dockerfile` sets `0.0.0.0:8080`) | TCP `host:port` bind address. |
| `--workers`, `-w` | `MARMOR_WORKERS` | `available_parallelism().clamp(1, 8)` | Clamped to `1..=64`. |

### Routes

| Method and path | Request | Response |
| --- | --- | --- |
| `GET /health` | None | `200 OK` JSON: `{"status":"ok","version":"0.8.0","workers":N}` |
| `GET /spec` | Optional query `gbnf=1`, `dialect=compact`, or `topic=<name>` | `200 OK` `text/plain; charset=utf-8` |
| `POST /v1/eval` | JSON `{ code, strict?, dialect?, format?, size?, part?, unit?, assets? }` | `format="json"` (default) returns JSON (`ok`, `elapsed_ms`, `text`, `parts`, `diff`, `warnings`); `format="text"` returns `text/plain`; `glb`, `obj`, `stl`, `3mf`, `step`/`stp`, `png`, `svg` return binary + `X-Marmor-*` headers. |
| `POST /v1/process` | JSON `{ asset_base64, input_format?, output_format?, size?, yup?, scale?, center_z0?, decimate?, target_faces?, unit? }` | `scale` accepts a uniform number or `[sx, sy, sz]`; `target_faces` works with or without `decimate`. Returns binary mesh/render (`output_format` defaults to `"glb"`) + `X-Marmor-*` headers. |

### Binary response headers

- `X-Marmor-Exec-Ms`: execution duration in milliseconds.
- `X-Marmor-Watertight`: `true` or `false`.
- `X-Marmor-NonManifold`: integer count of non-manifold edges.
- `X-Marmor-Verts`: integer vertex count.
- `X-Marmor-Faces`: integer face count.

### Hardcoded limits and error status codes

| Limit / guard | Value in `crates/marmor-server/src/main.rs` | HTTP status on violation |
| --- | --- | --- |
| Host filesystem access | `scene.allow_fs_import = false` (assets via base64 only) | `422 Unprocessable Entity` |
| Max statements per request | `scene.max_statements = 1_024` | `422 Unprocessable Entity` |
| Max request body size | `MAX_BODY_BYTES = 16 MiB` (`16 * 1024 * 1024`) | `413 Payload Too Large` |
| Max header line / header count | `16 KiB` per line, `128` lines, `64` unique headers | `431 Request Header Fields Too Large` |
| Chunked request bodies | Rejected (`Content-Length` required) | `501 Not Implemented` |
| Worker queue capacity | `workers * 8` bounded `sync_channel` | `503 Service Unavailable` |
| Socket read/write timeouts | `15` seconds each | Connection closed |
| Worker panic recovery | `std::panic::catch_unwind` | `500 Internal Server Error` |
