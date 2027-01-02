import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, readFileSync, readdirSync, statSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { loadMarmor, evalPipe, exportMesh, renderPng, drawSvg, getSpec, getSpecTopic } from "../lib/index.mjs";
import {
  loadMarmor as loadEdgeMarmor,
  evalPipe as evalEdgePipe,
  exportMesh as exportEdgeMesh,
  renderPng as renderEdgePng,
  drawSvg as drawEdgeSvg,
  getSpec as getEdgeSpec,
  getSpecTopic as getEdgeSpecTopic,
} from "../lib/edge.mjs";

import { SKILLS } from "../bin/skills.mjs";

const __dirname = dirname(fileURLToPath(import.meta.url));
const ROOT = join(__dirname, "..");
const tmp = mkdtempSync(join(tmpdir(), "marmor-npm-test-"));

/** Run node with `input` on stdin; resolves with everything it printed, whatever the exit code. */
function runWithInput(args, input) {
  return new Promise((resolve) => {
    const p = spawn(process.execPath, args);
    let out = "";
    p.stdout.on("data", (d) => (out += d));
    p.stderr.on("data", (d) => (out += d));
    p.on("close", () => resolve(out));
    p.stdin.end(input);
  });
}

try {
  // 1. JS / WASM ESM Library API
  const specPipe = await getSpec();
  assert.ok(specPipe.includes("Marmor-Pipe"), "specPipe contains Marmor-Pipe");
  const gbnf = await getSpec({ gbnf: true });
  assert.ok(/root\s+::=/.test(gbnf), "gbnf contains root rule");
  const deformTopic = await getSpecTopic("deform");
  assert.ok(deformTopic.includes("solidify"), "specTopic(deform) includes solidify");

  const flangeCode = `
flange = box(4, 2, 0.4)
  | mat("brushed_steel", color=(0.55, 0.68, 0.85), metallic=0.9, roughness=0.25)
  | cut(cyl(0.5, 1.0))
  | cut(cyl(0.25, 1.0), at=[(-1.4,-0.5,0), (-1.4,0.5,0), (1.4,-0.5,0), (1.4,0.5,0)])
section(flange, 0.0)
`;
  const obs = await evalPipe(flangeCode, { strict: true });
  assert.equal(obs.ok, true);
  assert.ok(obs.text.includes("WT=ok") && obs.text.includes("NM=0"), obs.text);

  for (const fmt of ["glb", "step", "3mf", "stl", "obj"]) {
    const bytes = await exportMesh(flangeCode, fmt, { strict: true });
    assert.ok(bytes instanceof Uint8Array && bytes.length > 100, `export ${fmt} non-empty`);
  }
  // Several files do not fit into one array of bytes.
  await assert.rejects(() => exportMesh(flangeCode, "gltf", { strict: true }), /only the native program writes; use \.glb/);
  const png = await renderPng(flangeCode, 256, { strict: true });
  assert.equal(png[0], 0x89);
  assert.equal(png[1], 0x50); // PNG signature
  const svg = await drawSvg(flangeCode, { strict: true });
  assert.ok(svg.includes("<svg") && svg.includes("MARMOR"), "valid SVG blueprint");

  // Stateful session + tx checkpoint/rollback
  const engine = await loadMarmor();
  const s = engine.createSession();
  s.eval("a = box(2, 2, 2)", { strict: true });
  assert.ok(s.tx("checkpoint", "v1").includes("OK checkpoint"));
  s.eval("b = cyl(0.5, 4)", { strict: true });
  assert.ok(s.inspect().text.includes("parts=2"));
  assert.ok(s.tx("rollback", "v1").includes("parts=1"));
  s.free();
  // Material images on WASM: the commands attach the files a script names, and the .glb holds them.
  const texPath = join(tmp, "tex.png").replaceAll("\\", "/");
  const texBytes = Buffer.from(await renderPng("a = box(1,1,1)", 64));
  writeFileSync(texPath, texBytes);
  const texScript = join(tmp, "tex.marmor");
  writeFileSync(texScript, `p = box(1,1,1) | mat("m", color_map="${texPath}", normal_map = "${texPath}")`);
  const texGlb = join(tmp, "tex.glb");
  execFileSync("node", [join(ROOT, "bin", "marmor.mjs"), "eval", "--strict", "--out", texGlb, texScript], { encoding: "utf-8" });
  const texOut = readFileSync(texGlb);
  assert.ok(texOut.includes(texBytes), "textured .glb embeds the image file unchanged");
  assert.ok(texOut.includes('"normalTexture"'), "textured .glb has a normal texture");

  // Fonts on WASM: no file system, so text3d(font=) reads the bytes from the session's assets.
  const fs2 = engine.createSession();
  let noFont;
  try {
    noFont = fs2.eval(`t = text3d("Hi", size=1, font="missing.ttf", extrude=0.1)`, {});
  } catch (err) {
    noFont = { ok: false, text: String(err?.message ?? err) };
  }
  assert.equal(noFont.ok, false);
  assert.ok(noFont.text.includes("insertAsset"), `font error names the asset route: ${noFont.text}`);
  // The repository's font (Roboto Regular, tests/fonts, Apache-2.0), attached as an asset.
  fs2.insertAsset("Roboto-Regular.ttf", readFileSync(join(ROOT, "tests", "fonts", "Roboto-Regular.ttf")));
  const withFont = fs2.eval(`t = text3d("Hi", size=1, font="Roboto-Regular.ttf", extrude=0.1)`, { strict: true });
  assert.equal(withFont.ok, true, withFont.text);
  fs2.free();
  console.log("PASS 1/5: JS/WASM ESM API (GLB/STEP/3MF/STL/OBJ/PNG/SVG + stateful tx)");

  // 1b. Cloudflare Workers / Edge / Browser compatibility (zero node:* imports + WebAssembly.Module + Response + trap recovery)
  const edgeSrc = readFileSync(join(ROOT, "lib", "edge.mjs"), "utf-8");
  const workerdSrc = readFileSync(join(ROOT, "lib", "workerd.mjs"), "utf-8");
  const indexSrc = readFileSync(join(ROOT, "lib", "index.mjs"), "utf-8");
  assert.ok(!edgeSrc.includes("node:"), "lib/edge.mjs must contain zero node:* references");
  assert.ok(!workerdSrc.includes("node:"), "lib/workerd.mjs must contain zero node:* references");
  assert.ok(
    workerdSrc.includes("../wasm/marmor.wasm"),
    "lib/workerd.mjs must statically import ../wasm/marmor.wasm (ending in .wasm for Wrangler)"
  );
  assert.ok(
    !/^\s*import\s+.*["']node:/m.test(indexSrc),
    "lib/index.mjs must have zero top-level node:* imports"
  );

  const wasmBytes = readFileSync(join(ROOT, "wasm", "marmor.wasm"));
  const wasmModule = new WebAssembly.Module(wasmBytes);
  const edgeEngine1 = await loadEdgeMarmor(wasmModule);
  const edgeEngine2 = await loadEdgeMarmor(wasmModule);
  assert.equal(edgeEngine1, edgeEngine2, "WebAssembly.Module engine is cached");
  const edgeFresh = await loadEdgeMarmor(wasmModule, { fresh: true });
  assert.notEqual(edgeFresh, edgeEngine1, "{ fresh: true } allocates a distinct WASM instance");

  const edgeObs = await evalEdgePipe(flangeCode, { wasm: wasmModule, strict: true });
  assert.equal(edgeObs.ok, true);
  assert.ok(edgeObs.text.includes("WT=ok") && edgeObs.text.includes("NM=0"), edgeObs.text);
  const edgeGlb = await exportEdgeMesh(flangeCode, "glb", { wasm: wasmModule, strict: true });
  assert.ok(edgeGlb instanceof Uint8Array && edgeGlb.length > 500, "edge GLB non-empty");
  const edgePng = await renderEdgePng(flangeCode, 128, { wasm: wasmModule, strict: true });
  assert.equal(edgePng[0], 0x89);
  assert.equal(edgePng[1], 0x50);
  const edgeSvg = await drawEdgeSvg(flangeCode, { wasm: wasmModule, strict: true });
  assert.ok(edgeSvg.includes("<svg"));
  assert.ok((await getEdgeSpec({ wasm: wasmModule })).includes("Marmor-Pipe"));
  assert.ok((await getEdgeSpecTopic("deform", { wasm: wasmModule })).includes("solidify"));

  const es = edgeEngine1.createSession();
  es.eval("a = box(1,1,1, z0=0)\nb = cyl(0.3, 2, z0=1)", { strict: true });
  const cleanLint = es.lint();
  assert.equal(cleanLint.clean, true, `expected clean lint, got ${JSON.stringify(cleanLint)}`);
  assert.equal(cleanLint.contacts.length, 1);
  assert.equal(cleanLint.contacts[0].kind, "FlushContact");
  es.eval("clash = box(1,1,1, at=(0.2,0,0.5))", { strict: true });
  const badLint = es.lint();
  assert.equal(badLint.clean, false);
  assert.ok(badLint.findings.some((f) => f.code === "PART_INTERSECTION"), JSON.stringify(badLint));
  const sceneGlb = es.exportSceneBytes();
  assert.ok(sceneGlb instanceof Uint8Array && sceneGlb.length > 200, "edge exportSceneBytes non-empty");
  es.free();

  // Browser Response + WebAssembly.Instance loading paths
  const fakeRes = new Response(wasmBytes, { headers: { "content-type": "application/wasm" } });
  const resEngine = await loadEdgeMarmor(fakeRes, { fresh: true });
  const rs = resEngine.createSession();
  assert.equal(rs.eval("a = box(1,1,1)", { strict: true }).ok, true);
  rs.free();

  const rawInstance = new WebAssembly.Instance(wasmModule, {});
  const instEngine = await loadMarmor(rawInstance, { fresh: true });
  const is = instEngine.createSession();
  assert.equal(is.eval("a = cyl(0.5, 2)", { strict: true }).ok, true);
  is.free();

  // Trap recovery: WebAssembly.RuntimeError evicts cached engine cleanly
  const trapMod = new WebAssembly.Module(wasmBytes);
  const cachedBeforeTrap = await loadEdgeMarmor(trapMod);
  cachedBeforeTrap.exports = {
    ...cachedBeforeTrap.exports,
    marmor_spec() {
      throw new WebAssembly.RuntimeError("unreachable");
    },
  };
  assert.throws(() => cachedBeforeTrap.spec(), WebAssembly.RuntimeError);
  const recoveredEngine = await loadEdgeMarmor(trapMod);
  assert.notEqual(recoveredEngine, cachedBeforeTrap, "trapped WASM engine is evicted from cache");
  assert.ok(recoveredEngine.spec().includes("Marmor-Pipe"));
  console.log("PASS 2/5: Edge / Cloudflare Workers / Browser API (WebAssembly.Module, Response, trap recovery, zero node:*)");

  // 2. CLI bin/marmor.mjs
  const pkgVersion = JSON.parse(readFileSync(join(ROOT, "package.json"), "utf-8")).version;
  const cli = join(ROOT, "bin", "marmor.mjs");
  const ver = execFileSync(process.execPath, [cli, "--version"], { encoding: "utf-8" }).trim();
  assert.equal(ver, `marmor ${pkgVersion}`, ver);

  const cliGlb = join(tmp, "cli.glb");
  const cliPng = join(tmp, "cli.png");
  const cliSvg = join(tmp, "cli.svg");
  const cliOut = execFileSync(
    process.execPath,
    [cli, "eval", "--strict", "--out", cliGlb, "--render", cliPng, "--draw", cliSvg],
    { input: flangeCode, encoding: "utf-8" }
  );
  assert.ok(cliOut.includes("WT=ok") && cliOut.includes("NM=0"), cliOut);
  assert.ok(statSync(cliGlb).size > 500 && statSync(cliPng).size > 1000 && statSync(cliSvg).size > 500);

  // CLI --unit flag and unit-labeled SVG blueprints
  const mmSvg = join(tmp, "mm.svg");
  const mmOut = execFileSync(
    process.execPath,
    [cli, "eval", "--strict", "--unit", "mm", "--draw", mmSvg],
    { input: "p = box(100, 50, 20)\n", encoding: "utf-8" }
  );
  assert.ok(mmOut.includes("unit=mm"), mmOut);
  const mmSvgText = readFileSync(mmSvg, "utf-8");
  assert.ok(mmSvgText.includes("100.000 mm") && mmSvgText.includes("mm^3"), "SVG labels reflect --unit mm");

  // Multi-part CLI --scene parity (.glb/.obj/.3mf/.stl/.step + --render --view iso + --draw) and single-part NOTE
  const multiCode = `
    base = box(3, 3, 0.4, z0=0) | mat("wood", color=(0.25, 0.16, 0.10))
    steam = sphere(0.5, at=(0, 0, 1.2)) | mat("steam", color=(1, 1, 1), alpha=0.3, double_sided=true)
  `;
  const noSceneGlb = join(tmp, "no-scene.glb");
  const noSceneRun = await new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [cli, "eval", "--out", noSceneGlb], {
      stdio: ["pipe", "pipe", "pipe"],
    });
    let out = "";
    let err = "";
    child.stdout.on("data", (d) => (out += d.toString()));
    child.stderr.on("data", (d) => (err += d.toString()));
    child.on("error", reject);
    child.on("close", (code) => resolve({ code, out, err }));
    child.stdin.write(multiCode);
    child.stdin.end();
  });
  assert.equal(noSceneRun.code, 0, noSceneRun.err);
  assert.ok(noSceneRun.err.includes("--scene"), `expected --scene hint on stderr, got: ${noSceneRun.err}`);

  const multiSceneObj = join(tmp, "multi-scene.obj");
  const multiScene3mf = join(tmp, "multi-scene.3mf");
  const multiSceneStl = join(tmp, "multi-scene.stl");
  const multiSceneStep = join(tmp, "multi-scene.step");
  const multiSceneIsoPng = join(tmp, "multi-scene-iso.png");
  const multiSceneSvg = join(tmp, "multi-scene.svg");
  execFileSync(
    process.execPath,
    [cli, "eval", "--scene", "--out", multiSceneObj, "--render", multiSceneIsoPng, "--view", "iso", "--draw", multiSceneSvg],
    { input: multiCode, encoding: "utf-8" }
  );
  const sceneObjText = readFileSync(multiSceneObj, "utf-8");
  assert.ok(sceneObjText.includes("o base") && sceneObjText.includes("o steam"), "CLI --scene .obj exports all parts");
  assert.ok(statSync(multiSceneIsoPng).size > 500 && statSync(multiSceneSvg).size > 500);
  for (const p of [multiScene3mf, multiSceneStl, multiSceneStep]) {
    execFileSync(process.execPath, [cli, "eval", "--scene", "--out", p], {
      input: multiCode,
      encoding: "utf-8",
    });
    assert.ok(statSync(p).size > 200, `CLI --scene export empty: ${p}`);
  }
  const helpText = execFileSync(process.execPath, [cli, "--help"], { encoding: "utf-8" });
  assert.ok(helpText.includes("KEY OPTIONS:") && helpText.includes("--scene"), "CLI --help explains --scene");

  // Unknown CLI flags exit with status 2 (usage error)
  let badFlagCode = 0;
  try {
    execFileSync(process.execPath, [cli, "eval", "--bogus-flag"], { input: "p = box(1,1,1)\n", stdio: "pipe" });
  } catch (err) {
    badFlagCode = err.status;
  }
  assert.equal(badFlagCode, 2, "unknown flag must exit with code 2");

  // Issue #84: strict invariant violation exits with status 3 (while syntax error exits 1)
  let strictFailCode = 0;
  try {
    execFileSync(process.execPath, [cli, "eval", "--strict", "-"], { input: "a = torus(0.5, 1, 32, rings=16)\n", stdio: "pipe" });
  } catch (err) {
    strictFailCode = err.status;
  }
  assert.equal(strictFailCode, 3, "strict invariant violation must exit with code 3");

  let syntaxErrCode = 0;
  try {
    execFileSync(process.execPath, [cli, "eval", "--strict", "-"], { input: "a = box(1,\n", stdio: "pipe" });
  } catch (err) {
    syntaxErrCode = err.status;
  }
  assert.equal(syntaxErrCode, 1, "syntax error must exit with code 1");

  // Issue #58: --scene renders & draws all named parts, and --view selects single-angle camera
  const twoPartCode = "a = box(1, 1, 1)\nb = sphere(0.5) | move(3, 0, 0)\n";
  const singlePng = join(tmp, "single.png");
  const singleSvg = join(tmp, "single.svg");
  const scenePng = join(tmp, "scene.png");
  const sceneIsoPng = join(tmp, "scene-iso.png");
  const sceneSvg = join(tmp, "scene.svg");
  execFileSync(
    process.execPath,
    [cli, "eval", "--strict", "--render", singlePng, "--draw", singleSvg],
    { input: twoPartCode, encoding: "utf-8" }
  );
  execFileSync(
    process.execPath,
    [cli, "eval", "--strict", "--scene", "--render", scenePng, "--draw", sceneSvg],
    { input: twoPartCode, encoding: "utf-8" }
  );
  const renderOut = execFileSync(
    process.execPath,
    [cli, "render", "--scene", "--size", "256", "--view", "iso", "--out", sceneIsoPng],
    { input: twoPartCode, encoding: "utf-8" }
  );
  assert.match(renderOut, /^OK .*parts=2 [^\n]*\n$/, `render answers with its picture and one line, got:\n${renderOut}`);
  const singleSvgText = readFileSync(singleSvg, "utf-8");
  const sceneSvgText = readFileSync(sceneSvg, "utf-8");
  assert.ok(singleSvgText.includes("1.000 m"), "single-part SVG should span only sphere (1.000 m)");
  assert.ok(sceneSvgText.includes("4.000 m"), "scene SVG must span both box and shifted sphere (4.000 m)");
  const singlePngBytes = readFileSync(singlePng);
  const scenePngBytes = readFileSync(scenePng);
  const sceneIsoBytes = readFileSync(sceneIsoPng);
  assert.ok(!singlePngBytes.equals(scenePngBytes), "--scene --render PNG must differ from single-part PNG");
  assert.equal(sceneIsoBytes[0], 0x89);
  assert.equal(sceneIsoBytes[1], 0x50);
  const topViewBytes = await renderPng(twoPartCode, 128, { scene: true, view: "top", strict: true });
  assert.equal(topViewBytes[0], 0x89);
  assert.equal(topViewBytes[1], 0x50);
  // --critique prints the findings after the report, and prints nothing for a clean scene.
  const overlapping = "a = box(1,1,1)\nb = box(1,1,1) | move(0.5,0,0)\n";
  const critiqueOut = execFileSync(process.execPath, [cli, "eval", "--scene", "--critique"], { input: overlapping, encoding: "utf-8" });
  assert.ok(critiqueOut.includes("PART_INTERSECTION"), `eval --critique must print its findings, got:\n${critiqueOut}`);
  const cleanOut = execFileSync(process.execPath, [cli, "eval", "--scene", "--critique"], { input: twoPartCode, encoding: "utf-8" });
  assert.ok(!cleanOut.includes("lint["), `eval --critique must stay silent on a clean scene, got:\n${cleanOut}`);
  console.log("PASS 3/5: CLI bin/marmor.mjs (eval --strict, --unit mm, --scene, --view, exit codes, .glb/.png/.svg)");

  // 3. Test every recipe of every skill via npm WASM CLI + verify packaged docs/llms.txt links (#102, #103)
  const skillFiles = SKILLS.map((n) => (n === "marmor" ? "SKILL.md" : `skills/${n}/SKILL.md`));
  assert.deepEqual(readdirSync(join(ROOT, "skills")).sort(), SKILLS.filter((n) => n !== "marmor").sort(), "every folder in skills/ is listed");
  const recipes = skillFiles.flatMap((f) =>
    [...readFileSync(join(ROOT, f), "utf-8").matchAll(/```marmor\r?\n([\s\S]*?)\r?\n```/g)].map((m) => [f, m[1]])
  );
  assert.equal(recipes.filter(([f]) => f === "SKILL.md").length, 6, "SKILL.md has 6 recipes");
  const docsReadme = readFileSync(join(ROOT, "docs", "README.md"), "utf-8");
  assert.ok(docsReadme.includes("six smoke-tested `Marmor-Pipe` recipes"), "docs/README.md recipe count matches SKILL.md");
  const pkgJson = JSON.parse(readFileSync(join(ROOT, "package.json"), "utf-8"));
  assert.ok(pkgJson.files.includes("docs/**/*.md"), "package.json files must include docs/ so llms.txt links resolve");
  assert.ok(pkgJson.files.includes("skills/**/*.md"), "package.json files must include skills/");
  // Named one by one, so that a program someone leaves in bin/ is never published.
  assert.ok(!pkgJson.files.some((f) => /^(bin|lib)\/(.*\*.*)?$/.test(f)), "package.json names the files of bin/ and lib/");
  for (const f of ["bin", "lib"].flatMap((d) => readdirSync(join(ROOT, d)).map((n) => `${d}/${n}`)).filter((f) => /\.(mjs|d\.ts)$/.test(f))) {
    assert.ok(pkgJson.files.includes(f), `package.json files must include ${f}`);
  }
  const llmsTxt = readFileSync(join(ROOT, "llms.txt"), "utf-8");
  const docsLinks = [...llmsTxt.matchAll(/\]\((docs\/[^)]+)\)/g)].map((m) => m[1]);
  assert.ok(docsLinks.length >= 6, "llms.txt links docs/ pages");
  for (const rel of docsLinks) {
    assert.ok(statSync(join(ROOT, rel)).isFile(), `llms.txt link target missing: ${rel}`);
  }
  // Small textures here: the native tests run them at full size, and WASM bakes on one core.
  // Hair recipes use a picture that the Python script above them draws: without it their shape is still tested.
  const failed = [];
  const queue = recipes.map(([file, code]) => [file, code.replace(/\b(resolution|texture_size)=\d+/g, "$1=256").replace(/,\s*\w+_map="[^"/]+\.png"/g, "").replace(/\bgame_ready\(/g, "game_ready(ao_map_size=256, ")]);
  await Promise.all(
    Array.from({ length: 4 }, async () => {
      for (let next = queue.shift(); next; next = queue.shift()) {
        const [file, code] = next;
        const out = await runWithInput([cli, "eval", "--strict"], code);
        // A kit of placed copies has no named part to list; strict checks each copied model once.
        const copies = /^OK .* parts=0 insts=[1-9]/.test(out);
        // Feathers and leaf cards are open surfaces on purpose: then every part must be a surface reported sound.
        const parts = out.split("\n").filter((l) => /^- .* NM=\d+/.test(l));
        const cards = /^OK /.test(out) && parts.length > 0 && parts.every((l) => l.includes("kind=surface") && l.includes(" S=ok ") && l.includes(" NM=0 "));
        if (!copies && !cards && (!out.includes("WT=ok") || !out.includes("NM=0"))) failed.push(`${file}: ${out.slice(0, 600)}\n${code.slice(0, 300)}`);
      }
    })
  );
  assert.deepEqual(failed, [], "every skill recipe builds a watertight model or sound cards");
  const listed = execFileSync(process.execPath, [cli, "skills"], { encoding: "utf-8" });
  assert.ok(SKILLS.every((n) => listed.includes(n)), listed);
  assert.ok(execFileSync(process.execPath, [cli, "skills", "uv"], { encoding: "utf-8" }).includes("name: marmor-uv"));
  execFileSync(process.execPath, [cli, "skills", "--install", join(tmp, "agent")], { encoding: "utf-8" });
  for (const [i, n] of SKILLS.entries()) {
    assert.equal(readFileSync(join(tmp, "agent", n, "SKILL.md"), "utf-8"), readFileSync(join(ROOT, skillFiles[i]), "utf-8"));
  }
  console.log(`PASS 4/5: ${SKILLS.length} skills (${recipes.length}/${recipes.length} recipes verified on WASM CLI; list, print, install)`);

  // 4. MCP stdio server bin/marmor-mcp.mjs (full native parity: fused eval+out, batch paths[], view, inspect(part), delta-first, staleness, --log)
  const mcpGlb = join(tmp, "mcp.glb");
  const mcpSceneGlb = join(tmp, "mcp-scene.glb");
  const mcpPng = join(tmp, "nested", "mcp.png");
  const mcpIsoPng = join(tmp, "mcp-iso.png");
  const mcpSvg = join(tmp, "mcp-scene.svg");
  const mcpLog = join(tmp, "mcp-session.jsonl");
  const requests = [
    { jsonrpc: "2.0", id: 1, method: "initialize", params: {} },
    { jsonrpc: "2.0", id: 2, method: "tools/list", params: {} },
    {
      jsonrpc: "2.0",
      id: 3,
      method: "tools/call",
      params: {
        name: "eval",
        arguments: {
          code: "p0 = box(2,2,1) | bevel(vertical, 0.2)\np1 = box(1,1,1, at=(4,0,0))\np2 = cyl(0.5, 1, at=(8,0,0))",
          strict: true,
          out: [mcpIsoPng, mcpSceneGlb, mcpSvg],
          scene: true,
          size: 128,
          view: "iso",
        },
      },
    },
    { jsonrpc: "2.0", id: 4, method: "tools/call", params: { name: "inspect", arguments: { topic: "deform" } } },
    { jsonrpc: "2.0", id: 5, method: "tools/call", params: { name: "inspect", arguments: { part: "p2" } } },
    { jsonrpc: "2.0", id: 6, method: "tools/call", params: { name: "tx", arguments: { action: "checkpoint", tag: "base" } } },
    { jsonrpc: "2.0", id: 7, method: "tools/call", params: { name: "eval", arguments: { code: "p1 = p1 | bevel(vertical, 0.1)", strict: true } } },
    { jsonrpc: "2.0", id: 8, method: "tools/call", params: { name: "export", arguments: { paths: [mcpGlb, mcpPng], size: 256, view: "front" } } },
    { jsonrpc: "2.0", id: 9, method: "tools/call", params: { name: "inspect", arguments: { lint: true } } },
    { jsonrpc: "2.0", id: 10, method: "tools/call", params: { name: "eval", arguments: { code: "clash = box(2,2,2, at=(0.5,0,0))" } } },
    { jsonrpc: "2.0", id: 11, method: "tools/call", params: { name: "eval", arguments: { code: "bad = box(1,1,1) | solidify(\"a\")" } } },
    { jsonrpc: "2.0", id: 12, method: "tools/call", params: { name: "eval", arguments: { code: "extra = box(1,1,1, at=(12,0,0))", out: [join(tmp, "bad.xyz")], scene: true } } },
  ];
  const mcpResponses = await new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [join(ROOT, "bin", "marmor-mcp.mjs"), "--log", mcpLog], {
      stdio: ["pipe", "pipe", "pipe"],
    });
    let out = "";
    let err = "";
    child.stdout.on("data", (d) => (out += d.toString()));
    child.stderr.on("data", (d) => (err += d.toString()));
    child.on("error", reject);
    child.on("close", (code) => {
      if (code !== 0) return reject(new Error(`MCP exited ${code}: ${err}`));
      resolve(out.trim().split("\n").map((l) => JSON.parse(l)));
    });
    child.stdin.write(requests.map((r) => JSON.stringify(r)).join("\n") + "\n");
    child.stdin.end();
  });

  assert.equal(mcpResponses.length, 12);
  assert.equal(mcpResponses[1].result.tools.length, 4);
  assert.equal(mcpResponses[1].result.tools[0].inputSchema.properties.part.type, "string");
  for (let i = 2; i <= 9; i++) {
    assert.equal(
      mcpResponses[i].result.isError,
      false,
      `MCP tool call ${i} unexpectedly errored: ${JSON.stringify(mcpResponses[i])}`
    );
  }
  // Fused eval + out[] returned text + inline iso PNG (and 0 lint tokens on clean scene)
  assert.ok(mcpResponses[2].result.content[0].text.includes("WT=ok"));
  assert.ok(!mcpResponses[2].result.content[0].text.includes("lint["));
  assert.ok(mcpResponses[2].result.content[0].text.includes("scene iso preview"));
  assert.equal(mcpResponses[2].result.content.length, 2);
  assert.equal(mcpResponses[2].result.content[1].type, "image");
  assert.ok(mcpResponses[3].result.content[0].text.includes("solidify"));
  // Single-part drill-down omits p0/p1, reports sync status, and includes compiled CAD features
  const partText = mcpResponses[4].result.content[0].text;
  assert.ok(partText.includes("- p2:") && !partText.includes("- p0:") && partText.includes("sync: rev=r1"), partText);
  assert.ok(partText.includes("features(p2):") && partText.includes("boss axis=+z r=0.500") && partText.includes("wall_p01="), partText);
  // Delta-first incremental eval collapses unchanged p0, p2 and reports stale render/export
  const incText = mcpResponses[6].result.content[0].text;
  assert.ok(incText.includes("unchanged(2): p0, p2 (all WT=ok)"), incText);
  assert.ok(incText.includes("sync: rev=r2 render=r1(stale) export=r1(stale)"), incText);
  // Batched export(paths[]) auto-creates nested dirs, returns inline front PNG, and warns about single-part multi-part export
  const pngContent = mcpResponses[7].result.content;
  assert.equal(pngContent.length, 2, "PNG export must return text + inline MCP image block");
  assert.ok(pngContent[0].text.includes("NOTE: exported last part 'p1' only (parts=3); pass scene=true for all parts"), pngContent[0].text);
  assert.equal(pngContent[1].type, "image");
  assert.equal(pngContent[1].mimeType, "image/png");
  assert.ok(Buffer.from(pngContent[1].data, "base64").subarray(0, 4).equals(Buffer.from([0x89, 0x50, 0x4e, 0x47])));
  assert.ok(statSync(mcpGlb).size > 200 && statSync(mcpSceneGlb).size > 200 && statSync(mcpPng).size > 1000 && statSync(mcpIsoPng).size > 1000 && statSync(mcpSvg).size > 500);
  // Verify MCP inspect({ lint: true }) reports clean lint
  const lintText = mcpResponses[8].result.content[0].text;
  assert.ok(lintText.includes("OK lint: 0 findings"), lintText);
  // Verify auto-critique piggybacks onto MCP eval when an intersection is introduced
  const clashText = mcpResponses[9].result.content[0].text;
  assert.ok(clashText.includes("lint[WARN|PART_INTERSECTION]"), clashText);
  // Verify progressive-topic op error includes inline usage hint
  assert.equal(mcpResponses[10].result.isError, true);
  assert.ok(mcpResponses[10].result.content[0].text.includes("(usage: solidify(t=0.01, offset=-1") && mcpResponses[10].result.content[0].text.includes("solidify(t, offset=-1.0, mitre=true|open_top=false)"),mcpResponses[10].result.content[0].text);
  // Verify partial eval(out=[...]) export failure preserves obs.text and reports committed revision
  assert.equal(mcpResponses[11].result.isError, true);
  const partialText = mcpResponses[11].result.content[0].text;
  assert.ok(partialText.includes("- extra:") && partialText.includes("failed after eval succeeded (scene at r"), partialText);
  // Verify JSONL session journal
  const journal = readFileSync(mcpLog, "utf-8").trim().split("\n").map((l) => JSON.parse(l));
  assert.equal(journal.length, 10);
  assert.equal(journal[0].rec, "r1");
  assert.equal(journal[4].stale_render, true);
  assert.equal(journal[5].stale_render, false);
  console.log("PASS 5/5: MCP stdio server bin/marmor-mcp.mjs (fused eval+out, auto-lint, inline hints, batch paths[], view, inspect(part+features), delta-first, staleness, --log)");
} finally {
  rmSync(tmp, { recursive: true, force: true });
}
