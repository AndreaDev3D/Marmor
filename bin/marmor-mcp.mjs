#!/usr/bin/env node
/**
 * marmor-3d-mcp — Compact stdio JSON-RPC 2.0 MCP server (4 tools, ~1,700 o200k tokens).
 * Powered by Marmor's bundled pure-Rust WebAssembly engine (zero external dependencies).
 * Full parity with native `marmor-mcp`: fused `eval(out=[...])`, batched `export(paths=[...])`,
 * named `view`, single-part `inspect(part=...)`, staleness tracking, and `--log`/`MARMOR_MCP_LOG`.
 */

import { readFileSync } from "node:fs";
import { appendFile, mkdir, readFile, stat, writeFile } from "node:fs/promises";
import { dirname, extname, isAbsolute, join } from "node:path";
import { performance } from "node:perf_hooks";
import { createInterface } from "node:readline";
import { filmView, loadMarmor } from "../lib/index.mjs";
import { writeBlendFromGlbBytes } from "./blend-bridge.mjs";

const VERSION = JSON.parse(
  readFileSync(new URL("../package.json", import.meta.url), "utf-8")
).version;

function buildToolsSchema(specPipe) {
  return [
    {
      name: "eval",
      description: `Run Marmor-Pipe (strict=true default auto-rolls back; auto-lints; out[] exports + inline PNG).\n${specPipe}`,
      inputSchema: {
        type: "object",
        properties: {
          code: { type: "string" },
          strict: { type: "boolean" },
          draft: { type: "boolean", description: "Textures at most 512 px, for trials." },
          out: {
            type: "array",
            items: { type: "string" },
            description: "Export/render paths (.png returns inline).",
          },
          part: { type: "string" },
          scene: { type: "boolean", description: "All parts." },
          size: { type: "integer" },
          view: {
            type: "string",
            description: "quad|front|back|right|left|top|iso, plus +photo[=samples][+light=studio|soft|dark|sun|sunset|overcast] (path traced, slow) |+wire|+tris|+clay|+density|+rig (bones, joints, sockets), @clip[:seconds]; .gif plays the clip or a turn",
          },
          camera: {
            type: "object",
            description:
              "Measured ortho PNG: {view|right+up, center:[x,y,z]|origin_px, scale:px/unit, size:[w,h], mode:shaded|mask, background:transparent}; first person: {eye,look,fov,size,mode} (topic tiling); with view iso@clip:0.8 at that moment, .gif films the clip",
          },
        },
        required: ["code"],
      },
    },
    {
      name: "inspect",
      description: "Scene invariants, single-part features, full lint/contacts, or topic spec.",
      inputSchema: {
        type: "object",
        properties: {
          topic: {
            type: "string",
            enum: ["bevel", "deform", "curves", "uv", "remesh", "scene", "surface", "fit", "edit", "modifiers", "topo", "procedural", "sculpt", "attributes", "materials", "painting", "baking", "tiling", "materials_list"],
            description: "Spec topic.",
          },
          part: { type: "string" },
          lint: { type: "boolean" },
          fit: { description: "Reference fit: calibration JSON path or object (topic fit)." },
          tol: { type: "number", description: "Fit tolerance, reference px." },
          out: { type: "string", description: "Fit overlay PNG path." },
        },
      },
    },
    {
      name: "tx",
      description: "CoW snapshot (eval strict=true already auto-rolls back errors).",
      inputSchema: {
        type: "object",
        properties: {
          action: { type: "string", enum: ["checkpoint", "rollback", "undo", "reset"] },
          tag: { type: "string" },
        },
        required: ["action"],
      },
    },
    {
      name: "export",
      description: "Export .glb/.usdz/.usda/.step/.3mf/.stl/.obj/.svg/.blend/.gif/.png (PNGs return inline).",
      inputSchema: {
        type: "object",
        properties: {
          path: { type: "string" },
          paths: { type: "array", items: { type: "string" } },
          part: { type: "string" },
          scene: { type: "boolean", description: "All parts." },
          size: { type: "integer", description: "PNG px." },
          view: { type: "string", description: "See eval.view." },
          camera: { type: "object", description: "Measured ortho PNG (see eval.camera)." },
        },
      },
    },
  ];
}

function parseLogPath(argv, envLog) {
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === "--log" && i + 1 < argv.length) {
      const val = argv[i + 1].trim();
      if (val) return val;
    } else if (argv[i].startsWith("--log=")) {
      const val = argv[i].slice("--log=".length).trim();
      if (val) return val;
    }
  }
  const envVal = typeof envLog === "string" ? envLog.trim() : "";
  return envVal || null;
}

function collectEvalOutPaths(args) {
  if (args?.out == null) return [];
  if (typeof args.out === "string") {
    const s = args.out.trim();
    if (!s) throw new Error("'out' path must be non-empty");
    return [s];
  }
  if (!Array.isArray(args.out)) {
    throw new Error("'out' must be a path string or array of path strings");
  }
  const out = [];
  for (const item of args.out) {
    if (typeof item !== "string" || !item.trim()) {
      throw new Error("every entry in 'out' must be a non-empty string");
    }
    const s = item.trim();
    if (!out.includes(s)) out.push(s);
  }
  return out;
}

function collectExportPaths(args) {
  const out = [];
  if (args?.path !== undefined) {
    if (typeof args.path !== "string" || !args.path.trim()) {
      throw new Error("'path' must be a non-empty string");
    }
    out.push(args.path.trim());
  }
  if (args?.paths !== undefined) {
    if (!Array.isArray(args.paths)) {
      throw new Error("'paths' must be an array of non-empty strings");
    }
    for (const item of args.paths) {
      if (typeof item !== "string" || !item.trim()) {
        throw new Error("every entry in 'paths' must be a non-empty string");
      }
      const s = item.trim();
      if (!out.includes(s)) out.push(s);
    }
  }
  if (out.length === 0) {
    throw new Error("missing 'path' or non-empty 'paths'");
  }
  return out;
}

async function exportSinglePath(session, p, { part, isScene, size, view, camera }) {
  const parent = dirname(p);
  if (parent && parent !== ".") {
    await mkdir(parent, { recursive: true });
  }
  const ext = extname(p).replace(/^\./, "").toLowerCase();
  if ((ext === "png" || ext === "gif") && camera) {
    const t0 = performance.now();
    const [name, clip] = String(view ?? "").split("@");
    const over = name.split("+").slice(1).filter((w) => w.trim().toLowerCase() !== "gif").join("+");
    const cam = { ...(clip ? { pose: clip } : {}), ...(over ? { mode: over } : {}), ...camera, film: ext === "gif" };
    const bytes = session.renderMeasuredPngBytes(cam, { part, scene: isScene });
    await writeFile(p, bytes);
    const ms = performance.now() - t0;
    return [`OK rendered measured ${isScene ? "scene " : ""}preview '${p}' [${ms.toFixed(2)}ms]`, ext === "png" ? bytes : null];
  }
  if (isScene) {
    const partsCount = Object.keys(session.inspect().parts ?? {}).length;
    if (ext === "png" || ext === "gif") {
      const t0 = performance.now();
      const bytes = session.exportViewPngBytes({ size, view: filmView(ext, view), scene: true });
      await writeFile(p, bytes);
      const ms = performance.now() - t0;
      return [
        `OK rendered ${size}x${size} scene ${view} preview '${p}' (parts=${partsCount}) [${ms.toFixed(2)}ms]`,
        ext === "png" ? bytes : null,
      ];
    }
    if (ext === "svg") {
      const t0 = performance.now();
      const svg = session.exportSceneSvg();
      await writeFile(p, svg, "utf-8");
      const ms = performance.now() - t0;
      return [
        `OK drew scene engineering blueprint '${p}' (parts=${partsCount}) [${ms.toFixed(2)}ms]`,
        null,
      ];
    }
    if (ext === "blend") {
      await writeBlendFromGlbBytes(session.exportSceneBytes("glb"), p);
      const byteLen = (await stat(p)).size;
      return [`OK exported multi-node scene '${p}' (${byteLen} bytes, parts=${partsCount})`, null];
    }
    const bytes = session.exportSceneBytes(ext);
    await writeFile(p, bytes);
    return [`OK exported multi-node scene '${p}' (${bytes.length} bytes, parts=${partsCount})`, null];
  }

  const t0 = performance.now();
  if (ext === "png" || ext === "gif") {
    const bytes = session.exportViewPngBytes({ part, size, view: filmView(ext, view), scene: false });
    await writeFile(p, bytes);
    const ms = performance.now() - t0;
    return [`OK rendered ${size}x${size} ${view} preview '${p}' [${ms.toFixed(2)}ms]`, ext === "png" ? bytes : null];
  }
  if (ext === "blend") {
    await writeBlendFromGlbBytes(session.exportBytes("glb", { part }), p);
  } else {
    const writtenBytes = session.exportBytes(ext, { part, size });
    await writeFile(p, writtenBytes);
  }
  const ms = performance.now() - t0;
  if (ext === "svg") {
    return [`OK drew engineering blueprint '${p}' [${ms.toFixed(2)}ms]`, null];
  }
  const inv = session.invariants(part);
  return [
    `OK exported '${p}' V=${inv.verts} F=${inv.faces} WT=${inv.watertight ? "ok" : "BAD"} NM=${inv.non_manifold_edges} vol=${Number(inv.volume).toFixed(3)}`,
    null,
  ];
}

function multiPartSingleExportNote(session, part, isScene) {
  if (isScene || part) return null;
  const sync = session.syncStatus();
  const count = Number(sync.parts ?? 0);
  if (count <= 1) return null;
  const last = sync.last_part || "last";
  return `NOTE: exported last part '${last}' only (parts=${count}); pass scene=true for all parts`;
}

async function preloadLocalAssets(session, code) {
  // Mesh files named in load()/import() and font files named in font=/bold_font=/italic_font=/
  // bold_italic_font= and images in color_map= / normal_map= ... of mat() (WASM has no file system; the engine reads them from the session's assets).
  const re = /(?:\b(?:load|import)\s*\(\s*(?:(?:path|file)\s*=\s*)?|\b(?:bold_italic_|bold_|italic_)?font\s*=\s*|\b(?:(?:color|opacity|metallic|roughness|ao|orm|normal|emissive|clearcoat)_map|normal)\s*=\s*)["']([^"']+)["']/g;
  const seen = new Set();
  for (const m of code.matchAll(re)) {
    const key = m[1].trim();
    if (!key || seen.has(key)) continue;
    seen.add(key);
    try {
      const bytes = await readFile(key);
      session.insertAsset(key, bytes);
    } catch {
      // Let Marmor's own load() report missing/invalid files cleanly
    }
  }
}

function parseCamera(args) {
  const cam = args?.camera;
  if (cam == null) return null;
  if (typeof cam !== "object" || Array.isArray(cam)) {
    throw new Error("camera: expected an object");
  }
  return cam;
}

/** `inspect(fit=...)`: attach the calibration's images, then report (+ overlay PNG when `out` is set). */
async function runFit(session, fit, args) {
  let cal = fit;
  let base = "";
  if (typeof fit === "string") {
    const p = fit.trim();
    cal = JSON.parse(await readFile(p, "utf-8"));
    base = dirname(p);
  }
  if (!cal || typeof cal !== "object" || !Array.isArray(cal.views)) {
    throw new Error("fit: calibration needs a 'views' array");
  }
  for (const v of cal.views) {
    for (const key of ["image", "mask"]) {
      const rel = v?.[key];
      if (typeof rel !== "string" || !rel) continue;
      const full = base && !isAbsolute(rel) ? join(base, rel) : rel;
      session.insertAsset(rel, await readFile(full));
    }
  }
  const tol = typeof args.tol === "number" ? args.tol : 0;
  const report = session.fit(cal, { tol });
  const lines = [report.text];
  const out = typeof args.out === "string" ? args.out.trim() : "";
  const pngs = [];
  if (out) {
    const bytes = session.fit(cal, { tol, overlay: true });
    const parent = dirname(out);
    if (parent && parent !== ".") await mkdir(parent, { recursive: true });
    await writeFile(out, bytes);
    lines.push(`overlay: ${out}`);
    pngs.push(bytes);
  }
  return [false, lines.join("\n"), pngs];
}

async function handleToolCall(engine, session, name, args) {
  try {
    if (name === "eval") {
      if (typeof args?.code !== "string") {
        return [true, "ERR: missing 'code' string", []];
      }
      const outPaths = collectEvalOutPaths(args);
      const camera = parseCamera(args);
      const strict = args.strict == null ? true : Boolean(args.strict);
      await preloadLocalAssets(session, args.code);
      const obs = session.eval(args.code, { strict, draft: Boolean(args.draft) });
      const lines = [obs.text];
      const critique = session.lint().critique;
      if (typeof critique === "string" && critique.length > 0) {
        lines.push(critique);
      }
      if (outPaths.length === 0) {
        return [false, lines.join("\n"), []];
      }
      const part = typeof args.part === "string" ? args.part.trim() : "";
      const isScene = args.scene === true;
      const size = Number.isInteger(args.size) ? args.size : 512;
      const view =
        typeof args.view === "string" && args.view.trim().length > 0 ? args.view.trim() : "quad";
      const pngs = [];
      for (const p of outPaths) {
        try {
          const [msg, pngBytes] = await exportSinglePath(session, p, { part, isScene, size, view, camera });
          lines.push(msg);
          if (pngBytes) pngs.push(pngBytes);
        } catch (exportErr) {
          const detail = exportErr instanceof Error ? exportErr.message : String(exportErr);
          const rev = session.syncStatus().rev;
          lines.push(`ERR: export '${p}' failed after eval succeeded (scene at r${rev}): ${detail}`);
          return [true, lines.join("\n"), []];
        }
      }
      const note = multiPartSingleExportNote(session, part, isScene);
      if (note) lines.push(note);
      return [false, lines.join("\n"), pngs];
    }
    if (name === "inspect") {
      if (typeof args?.topic === "string" && args.topic.trim().length > 0) {
        return [false, engine.specTopic(args.topic), []];
      }
      if (args?.fit != null) {
        return await runFit(session, args.fit, args);
      }
      if (args?.lint === true) {
        return [false, session.lint().text, []];
      }
      if (typeof args?.part === "string" && args.part.trim().length > 0) {
        const partName = args.part.trim();
        const obsText = session.inspectPart(partName);
        const featText = session.features(partName).text;
        return [false, `${obsText}\n${featText}`, []];
      }
      const obs = session.inspect();
      return [false, obs.text, []];
    }
    if (name === "tx") {
      const action = typeof args?.action === "string" ? args.action : "";
      const tag = typeof args?.tag === "string" ? args.tag : "default";
      const msg = session.tx(action, tag);
      return [false, msg, []];
    }
    if (name === "export") {
      const paths = collectExportPaths(args);
      const part = typeof args.part === "string" ? args.part.trim() : "";
      const isScene = args.scene === true;
      const size = Number.isInteger(args.size) ? args.size : 512;
      const view =
        typeof args.view === "string" && args.view.trim().length > 0 ? args.view.trim() : "quad";
      const camera = parseCamera(args);
      const lines = [];
      const pngs = [];
      for (const p of paths) {
        const [msg, pngBytes] = await exportSinglePath(session, p, { part, isScene, size, view, camera });
        lines.push(msg);
        if (pngBytes) pngs.push(pngBytes);
      }
      const note = multiPartSingleExportNote(session, part, isScene);
      if (note) lines.push(note);
      return [false, lines.join("\n"), pngs];
    }
    return [true, `ERR: unknown tool '${name}' (valid: eval, inspect, tx, export)`, []];
  } catch (err) {
    return [true, `ERR: ${err instanceof Error ? err.message : String(err)}`, []];
  }
}

async function appendJournal(logPath, recSeq, tool, args, session, isError, text, pngs, ms) {
  try {
    const parent = dirname(logPath);
    if (parent && parent !== ".") {
      await mkdir(parent, { recursive: true });
    }
    let sync = { rev: 0, stale_render: false, stale_export: false };
    try {
      sync = session.syncStatus();
    } catch {
      // Ignore if session trapped
    }
    const entry = {
      rec: `r${recSeq}`,
      tool,
      rev: sync.rev,
      ms: Math.round(ms * 100) / 100,
      ok: !isError,
      stale_render: sync.stale_render,
      stale_export: sync.stale_export,
      images: isError ? 0 : pngs.length,
      args,
      summary: String(text || "").split("\n")[0] || "",
      text,
    };
    await appendFile(logPath, JSON.stringify(entry) + "\n", "utf-8");
  } catch {
    // Non-fatal journal write failure
  }
}

async function runServer() {
  const logPath = parseLogPath(process.argv.slice(2), process.env.MARMOR_MCP_LOG);
  let engine = await loadMarmor();
  const specPipe = engine.spec({ dialect: "pipe", gbnf: false });
  const tools = buildToolsSchema(specPipe);
  let session = engine.createSession();
  let recSeq = 0;

  const rl = createInterface({ input: process.stdin, crlfDelay: Infinity });
  const send = (obj) => process.stdout.write(JSON.stringify(obj) + "\n");

  for await (const line of rl) {
    const trimmed = line.trim();
    if (!trimmed) continue;

    let req;
    try {
      req = JSON.parse(trimmed);
    } catch (err) {
      send({
        jsonrpc: "2.0",
        id: null,
        error: { code: -32700, message: `parse error: ${err.message}` },
      });
      continue;
    }

    if (!req || typeof req !== "object" || Array.isArray(req)) continue;
    if (req.id === undefined) continue;
    const { id, method } = req;

    if (method === "initialize") {
      send({
        jsonrpc: "2.0",
        id,
        result: {
          protocolVersion: "2024-11-05",
          capabilities: { tools: {} },
          serverInfo: { name: "marmor-mcp", version: VERSION },
        },
      });
    } else if (method === "ping") {
      send({ jsonrpc: "2.0", id, result: {} });
    } else if (method === "tools/list") {
      send({ jsonrpc: "2.0", id, result: { tools } });
    } else if (method === "tools/call") {
      const name = req.params?.name ?? "";
      const args = req.params?.arguments ?? {};
      recSeq += 1;
      const t0 = performance.now();
      const [isError, text, pngs] = await handleToolCall(engine, session, name, args);
      if (engine._trapped) {
        engine = await loadMarmor(undefined, { fresh: true });
        session = engine.createSession();
      }
      if (logPath) {
        await appendJournal(
          logPath,
          recSeq,
          name,
          args,
          session,
          isError,
          text,
          pngs,
          performance.now() - t0
        );
      }
      const content = [{ type: "text", text }];
      if (!isError && Array.isArray(pngs)) {
        for (const pngBytes of pngs) {
          if (pngBytes instanceof Uint8Array && pngBytes.length > 0) {
            content.push({
              type: "image",
              data: Buffer.from(pngBytes).toString("base64"),
              mimeType: "image/png",
            });
          }
        }
      }
      send({
        jsonrpc: "2.0",
        id,
        result: {
          content,
          isError,
        },
      });
    } else {
      send({
        jsonrpc: "2.0",
        id,
        error: { code: -32601, message: `method not found: ${method}` },
      });
    }
  }
  session.free();
}

runServer().catch((err) => {
  process.stderr.write(`ERR: ${err instanceof Error ? err.message : String(err)}\n`);
  process.exit(1);
});
