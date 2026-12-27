/**
 * marmor-3d/workerd — Zero-boilerplate Cloudflare Workers entrypoint.
 *
 * Selected automatically via the `workerd` export condition in package.json.
 * Statically imports `../wasm/marmor.wasm` (matching Wrangler's default `.wasm`
 * CompiledWasm bundling rule) so `evalPipe`, `exportMesh`, `renderPng`,
 * `drawSvg`, `getSpec`, and `loadMarmor()` work with zero setup.
 */

import marmorWasm from "../wasm/marmor.wasm";
import { _setDefaultWasmModule } from "./edge.mjs";

_setDefaultWasmModule(marmorWasm);

export {
  MarmorEngine,
  MarmorSession,
  loadMarmor,
  evalPipe,
  exportMesh,
  filmView,
  renderPng,
  drawSvg,
  getSpec,
  getSpecTopic,
} from "./edge.mjs";
