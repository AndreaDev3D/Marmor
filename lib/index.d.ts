export type WasmSource =
  | WebAssembly.Module
  | WebAssembly.Instance
  | MarmorEngine
  | ArrayBuffer
  | ArrayBufferView
  | Response
  | URL
  | string
  | Promise<
      | WebAssembly.Module
      | WebAssembly.Instance
      | MarmorEngine
      | ArrayBuffer
      | ArrayBufferView
      | Response
      | URL
      | string
    >;

export type MarmorDialect = "pipe" | "marmor-pipe" | "a" | "default" | "compact" | "dsl" | "marmor-dsl" | "b";
export type MarmorUnit = "m" | "cm" | "mm" | "um" | "in" | "ft";
export type MarmorExportFormat = "glb" | "usdz" | "usda" | "step" | "stp" | "3mf" | "stl" | "obj" | "svg" | "png" | "gif";
export type MarmorView = "quad" | "front" | "back" | "right" | "left" | "top" | "iso";
export type MarmorRenderView = MarmorView;

export interface MarmorSyncStatus {
  rev: number;
  stale_render: boolean;
  stale_export: boolean;
  parts: number;
  last_part: string | null;
  text: string;
}

export interface MarmorLintFinding {
  severity: "warn" | "info";
  code: string;
  part: string;
  message: string;
}

export interface MarmorPartContact {
  a: string;
  b: string;
  kind: "Intersecting" | "FlushContact" | "NearGap" | "Disjoint";
  min_distance: number;
}

export interface MarmorLintReport {
  clean: boolean;
  findings: MarmorLintFinding[];
  contacts: MarmorPartContact[];
  text: string;
  critique: string | null;
}

export interface MarmorInvariants {
  verts: number;
  edges: number;
  faces: number;
  tris: number;
  watertight: boolean;
  non_manifold_edges: number;
  boundary_edges: number;
  euler: number;
  genus: number;
  consistent_winding: boolean;
  degenerate_faces: number;
  nan_verts: number;
  components: number;
  signed_volume: number;
  volume: number;
  surface_area: number;
  bbox_min: [number, number, number];
  bbox_max: [number, number, number];
  size: [number, number, number];
  tags: Record<string, number>;
}

export interface MarmorPlanarRegion {
  orientation: string;
  normal: [number, number, number];
  offset: number;
  area: number;
  centroid: [number, number, number];
  bbox_min: [number, number, number];
  bbox_max: [number, number, number];
  span: [number, number, number];
  face_count: number;
}

export interface MarmorCylindricalFeature {
  kind: "bore" | "boss" | string;
  axis_label: string;
  axis: [number, number, number];
  center: [number, number, number];
  radius: number;
  diameter: number;
  height: number;
  arc_deg: number;
  face_count: number;
}

export interface MarmorWallThickness {
  min: number;
  median: number;
  samples: number;
}

export interface MarmorMeshFeatures {
  bbox_min: [number, number, number];
  bbox_max: [number, number, number];
  size: [number, number, number];
  center: [number, number, number];
  surface_area: number;
  symmetry: [boolean, boolean, boolean];
  wall_thickness: MarmorWallThickness | null;
  planes: MarmorPlanarRegion[];
  cylinders: MarmorCylindricalFeature[];
}

export interface MarmorFeaturesResult {
  part: string;
  unit: MarmorUnit | string;
  text: string;
  features: MarmorMeshFeatures;
}

export interface MarmorObservation {
  ok: boolean;
  elapsed_ms: number;
  parts: Record<string, MarmorInvariants>;
  diff: string;
  warnings: string[];
  text: string;
}

/**
 * Measured, pixel-registered orthographic camera (MCP `camera`, CLI `--center/--scale/--size`),
 * or a player's view with `eye` and `look` (CLI `--eye/--look/--fov`).
 */
export interface MarmorMeasuredCamera {
  /** Named axis: `front|back|right|left|top|bottom` (or give `right` + `up`). */
  view?: "front" | "back" | "right" | "left" | "top" | "bottom" | string;
  /** Image-right axis such as `"+x"` or `"-y"` (with `up`, instead of `view`). */
  right?: string;
  /** Image-up axis such as `"+z"`. */
  up?: string;
  /** Model point at the image centre (model units). */
  center?: [number, number, number];
  /** Image pixel of the model origin (alternative to `center`). */
  origin_px?: [number, number];
  /** Pixels per model unit (number or `[sx, sy]`). */
  scale?: number | [number, number];
  px_per_unit?: number | [number, number];
  /** Image size: square side or `[w, h]`. */
  size?: number | [number, number];
  width?: number;
  height?: number;
  /**
   * `shaded` (default) or `mask` (flat silhouette). Joined with `+`: `photo` (path traced;
   * `photo=256`, `light=sun`, `exposure=0.5`), and the overlays `wire`, `tris`, `clay`, `density`,
   * `density=512`; with `eye` also `blur` (how blurred textures look).
   */
  mode?: "shaded" | "mask" | string;
  /** First-person camera instead of the measured one: where the viewer's eye is (model units). */
  eye?: [number, number, number];
  /** What the eye looks at. */
  look?: [number, number, number];
  /** Lens opening of a `photo` taken with `eye`: 2.8 blurs what is nearer or farther than `look`. */
  fstop?: number;
  /** Vertical field of view in degrees (default 60). */
  fov?: number;
  /** A moment of a clip: `"open:0.8"`. With `film`, the clip's name alone. */
  pose?: string;
  /** Bytes of a GIF instead of a PNG: the clip in `pose`, or the model turning once. */
  film?: boolean;
  /** `studio` (default), `white`, or `transparent`. */
  background?: "studio" | "white" | "transparent";
  transparent?: boolean;
}

export interface MarmorFitDirStats {
  samples: number;
  mean_px: number;
  max_outside_px: number;
  max_inside_px: number;
}

export interface MarmorFitDeviation {
  rank: number;
  side: "outside" | "inside";
  max_px: number;
  max_units: number;
  mean_px: number;
  length_px: number;
  px_box: [number, number, number, number];
  axes: [string, string];
  range_a: [number, number];
  range_b: [number, number];
  within_tol: boolean;
  text: string;
}

export interface MarmorFitView {
  name: string;
  informational: boolean;
  /** Camera description, e.g. `back view, origin_px=(1035,380) ...`. */
  camera: string;
  /** Sheet-px to model mapping, e.g. `x = (1035 - px)/4.66, z = (380 - py)/4.66`. */
  mapping: string;
  /** Silhouette IoU (closed references only). */
  iou: number | null;
  area_model: number;
  area_ref: number | null;
  model_to_ref: MarmorFitDirStats | null;
  ref_to_model: MarmorFitDirStats | null;
  hausdorff_px: number | null;
  hausdorff_units: number | null;
  mean_px: number | null;
  mean_units: number | null;
  /** Percentage of contour samples inside the ±tol band. */
  within_tol_pct: number | null;
  tol_px: number;
  tol_units: number;
  /** `null` when no verdict could be made (e.g. model not visible). */
  pass: boolean | null;
  worst: MarmorFitDeviation[];
  notes: string[];
}

/** Reference-fit report (`inspect({fit})`, CLI `marmor fit --json`). */
export interface MarmorFitReport {
  /** All non-informational views passed. */
  pass: boolean;
  unit: string;
  views: MarmorFitView[];
  elapsed_ms: number;
  /** Validated calibration echo. */
  calibration: Record<string, unknown>;
  text: string;
}

export interface LoadMarmorOptions {
  /** Create a fresh WebAssembly.Instance instead of reusing the cached engine. */
  fresh?: boolean;
}

export interface SessionEvalOptions {
  /** Modeling notation: `"pipe"` (default) or `"compact"`. */
  dialect?: MarmorDialect;
  /** Roll back automatically if strict manifold/invariant checks fail (default `true`). */
  strict?: boolean;
  /** Trial build: every texture at most 512 px, quick shadows (default `false`). */
  draft?: boolean;
  /** Model unit (`m|cm|mm|um|in|ft`; defaults to current scene unit / `"m"`). */
  unit?: MarmorUnit | string;
}

export interface EvalOptions extends SessionEvalOptions {
  /** Optional WASM module/bytes/Response/URL for edge & browser runtimes. */
  wasm?: WasmSource;
}

export interface ExportOptions extends EvalOptions {
  /** Named part to export (defaults to the last assigned part). */
  part?: string;
  /** Combine/export all named scene parts instead of only the last part (`.glb`, `.png`, `.svg`). */
  scene?: boolean;
  /** Render resolution in pixels for PNG exports (default `512`). */
  size?: number;
  /** Camera view for PNG renders (`quad|front|back|right|left|top|iso`, default `"quad"`, plus `iso+photo`, `+light=sun`, `+exposure=0.5`, and overlays: `iso+wire`, `+tris`, `+clay`, `+rig`, `+density`; `iso@open:0.8` = a clip at 0.8 s; `iso+gif@open` = a film of it, `iso+gif` = a turn of the model). */
  view?: MarmorRenderView | string;
}

export interface EngineSpecOptions {
  dialect?: MarmorDialect;
  gbnf?: boolean;
}

export interface SpecOptions extends EngineSpecOptions {
  /** Optional WASM module/bytes/Response/URL for edge & browser runtimes. */
  wasm?: WasmSource;
}

export interface TopicOptions {
  /** Optional WASM module/bytes/Response/URL for edge & browser runtimes. */
  wasm?: WasmSource;
}

/** Stateful transactional modeling session backed by the WASM engine. */
export class MarmorSession {
  /** Set the session model unit (`m`, `cm`, `mm`, `um`, `in`, `ft`). */
  setUnit(unit: MarmorUnit | string): string;
  /** Attach an in-memory binary asset (`.glb`, `.obj`, `.stl`) for `load("name")` calls in WASM. */
  insertAsset(name: string, bytes: Uint8Array): string;
  /** Evaluate a modeling script transactionally and return invariants + diff. */
  eval(code: string, opts?: SessionEvalOptions): MarmorObservation;
  /** Inspect current scene invariants without mutating state. */
  inspect(): MarmorObservation;
  /** Inspect a single named part's invariants, tags, and sync status. */
  inspectPart(part: string): string;
  /** Return revision & render/export staleness status. */
  syncStatus(): MarmorSyncStatus;
  /** Run deterministic Layer A geometric craftsmanship lint & assembly contact graph. */
  lint(opts?: { includeRawBox?: boolean; onlyFloating?: boolean }): MarmorLintReport;
  /** Copy-on-write snapshot control: `checkpoint`, `rollback`, `undo`, or `reset`. */
  tx(action: "checkpoint" | "rollback" | "undo" | "reset", tag?: string): string;
  /** Export a part to `.glb`, `.usdz`, `.usda`, `.step`, `.3mf`, `.stl`, `.obj`, `.svg`, or `.png` bytes. */
  exportBytes(format: MarmorExportFormat, opts?: { part?: string; size?: number; view?: MarmorRenderView | string }): Uint8Array;
  /** Export all named scene parts as bytes (`.glb` default; also `.usdz`, `.usda`, `.obj`, `.3mf`, `.stl`, `.step`, `.svg`, `.png`). */
  exportSceneBytes(format?: MarmorExportFormat): Uint8Array;
  /** Render a studio PNG preview (`quad|front|back|right|left|top|iso`, plus overlays such as `iso+wire`) of all named scene parts combined. */
  exportScenePngBytes(size?: number, view?: MarmorView | string): Uint8Array;
  /** Render a named view (`quad|front|back|right|left|top|iso`, plus overlays such as `iso+wire`) PNG for a part or the full scene. */
  exportViewPngBytes(opts?: { part?: string; size?: number; view?: MarmorView | string; scene?: boolean }): Uint8Array;
  /** Render with a measured, pixel-registered orthographic camera (same object as MCP `camera`). */
  renderMeasuredPngBytes(camera: MarmorMeasuredCamera | string, opts?: { part?: string; scene?: boolean }): Uint8Array;
  /** Reference fit against a calibration (attach its images with `insertAsset` first); report or overlay PNG. */
  fit(calibration: object | string, opts?: { tol?: number; overlay?: false }): MarmorFitReport;
  fit(calibration: object | string, opts: { tol?: number; overlay: true }): Uint8Array;
  /** Render a 1200x900 dimensioned SVG blueprint of all named scene parts combined. */
  exportSceneSvg(): string;
  /** Compute topological & spatial invariants for the current or named part. */
  invariants(part?: string): MarmorInvariants;
  /** Compile (lazily cached) geometric features (planes, bores/bosses, symmetry, wall thickness). */
  features(part?: string): MarmorFeaturesResult;
  /** Release this session's memory from the WASM heap. */
  free(): void;
}

/** Loaded Marmor WebAssembly engine instance. */
export class MarmorEngine {
  constructor(instance: WebAssembly.Instance);
  /** Return the compact language reference or formal GBNF grammar. */
  spec(opts?: EngineSpecOptions): string;
  /** Return an on-demand domain spec (`bevel|deform|curves|uv|remesh|scene|surface|fit|edit|modifiers|topo|procedural|sculpt|attributes|materials|painting|baking|tiling|materials_list`). */
  specTopic(topic: string): string;
  /** Create a new stateful modeling session. */
  createSession(): MarmorSession;
}

/** Load and instantiate the Marmor WASM engine (cached by default). */
/** The view for a `.gif`: `iso@open` becomes `iso+gif@open`; other formats leave it as it is. */
export function filmView(format: MarmorExportFormat | string, view?: string): string;
export function loadMarmor(wasmSource?: WasmSource, opts?: LoadMarmorOptions): Promise<MarmorEngine>;
/** One-shot helper: evaluate a script and return the parsed Observation. */
export function evalPipe(code: string, opts?: EvalOptions): Promise<MarmorObservation>;
/** One-shot helper: evaluate a script and export binary bytes. */
export function exportMesh(
  code: string,
  format?: MarmorExportFormat,
  opts?: ExportOptions
): Promise<Uint8Array>;
/** One-shot helper: evaluate a script and render a 4-view studio PNG. */
export function renderPng(code: string, size?: number, opts?: ExportOptions): Promise<Uint8Array>;
/** One-shot helper: evaluate a script and render a 1200x900 dimensioned SVG blueprint string. */
export function drawSvg(code: string, opts?: ExportOptions): Promise<string>;
/** Return the compact language reference or formal GBNF grammar. */
export function getSpec(opts?: SpecOptions): Promise<string>;
/** Return an on-demand domain spec (`bevel|deform|curves|uv|remesh|scene|surface|fit|edit|modifiers|topo|procedural|sculpt|attributes|materials|painting|baking|tiling|materials_list`). */
export function getSpecTopic(topic: string, opts?: TopicOptions): Promise<string>;
