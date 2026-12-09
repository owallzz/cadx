import { existsSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import {
  detectFormat as wasmDetectFormat,
  initSync as initWasmSync,
  WasmCadDocument as WebWasmCadDocument,
} from "../wasm/web/cadx_wasm.js";

/** Supported CAD version strings accepted by read/write APIs. */
export type CadVersionCode =
  | "R12"
  | "R13"
  | "R14"
  | "R2000"
  | "R2004"
  | "R2007"
  | "R2010"
  | "R2013"
  | "R2018"
  | "AC1009"
  | "AC1012"
  | "AC1014"
  | "AC1015"
  | "AC1018"
  | "AC1021"
  | "AC1024"
  | "AC1027"
  | "AC1032";

/** Runtime execution backend for `cadx`. */
export type BackendKind = "auto" | "native" | "wasm";

export interface DocumentSummary {
  version: string;
  entity_count: number;
  model_space_count: number;
  paper_space_count: number;
  block_count: number;
  layer_count: number;
  layers: string[];
  bounds: [number, number, number, number, number, number] | null;
}

export interface PurgeReport {
  blocks_removed: number;
  layers_removed: number;
  linetypes_removed: number;
  text_styles_removed: number;
  dim_styles_removed: number;
}

export interface AuditReport {
  diagnostics: Array<{
    severity: string;
    code: string;
    message: string;
    location: string | null;
  }>;
  errors_found: number;
  errors_fixed: number;
}

export interface SvgExportOptions {
  lightBackground?: boolean;
  width?: number;
  height?: number;
}

export type PlotOutputFormat = "pdf" | "png" | "svg" | "hpgl2";
export type PlotOrientation = "auto" | "portrait" | "landscape";

export interface PlotOptions {
  format?: PlotOutputFormat;
  paper?: string;
  orientation?: PlotOrientation;
  margins?: number | [number, number, number, number];
  layout?: string;
  allLayouts?: boolean;
  scale?: string;
  area?: "extents" | "limits" | "layout";
  window?: [number, number, number, number];
  centerPlot?: boolean;
  dpi?: number;
  background?: string | [number, number, number] | [number, number, number, number];
  plotStyle?: string;
  lineweightScale?: number;
  plotLineweights?: boolean;
  plotTransparency?: boolean;
  plotUpsideDown?: boolean;
  defaultLineweightMm?: number;
  curveSegments?: number;
  showViewportBorders?: boolean;
}

export interface LayoutInfo {
  name: string;
  block_handle: number;
  is_model_space: boolean;
  tab_order: number;
  paper_width_mm: number;
  paper_height_mm: number;
}

interface RawDocHandle {
  readonly version: string;
  readonly entityCount: number;
  readonly layerCount: number;
  layerNames(): string[];
  addLayer(name: string, aci: number): string;
  addLine(
    x1: number,
    y1: number,
    z1: number,
    x2: number,
    y2: number,
    z2: number,
    layer?: string | null,
  ): string;
  addCircle(cx: number, cy: number, cz: number, radius: number, layer?: string | null): string;
  addArc(
    cx: number,
    cy: number,
    cz: number,
    radius: number,
    startRad: number,
    endRad: number,
    layer?: string | null,
  ): string;
  addLwPolyline(xyFlat: Float64Array | number[], closed: boolean, layer?: string | null): string;
  addText(x: number, y: number, z: number, text: string, height: number, layer?: string | null): string;
  translateAll(dx: number, dy: number, dz: number): void;
  scaleAll(sx: number, sy: number, sz: number): void;
  rotateZAll(angleRad: number): void;
  transformAllMatrix(rowMajor16: Float64Array | number[]): void;
  explodeEntity(handleHex: string): string[];
  purge(): string;
  auditJson(repair: boolean): string;
  summaryJson(): string;
  entitiesJson(): string;
  tessellateJson(curveSegments?: number | null): string;
  toSvg(lightBg?: boolean | null, width?: number | null, height?: number | null): string;
  toGeoJson(): string;
  listLayoutsJson(): string;
  plot(optionsJson?: string | null, ctbBytes?: Uint8Array | Buffer | null): Uint8Array;
  toDwg(version?: string | null): Uint8Array;
  toDwgEncrypted(password: string, version?: string | null): Uint8Array;
  toDxfAscii(version?: string | null): string;
  toDxfBinary(version?: string | null): Uint8Array;
  free?(): void;
}

interface NativeModule {
  detectFormat(bytes: Buffer | Uint8Array): string;
  libraryVersion(): string;
  NativeCadDocument: {
    new (version?: string | null): RawDocHandle & {
      saveFile(path: string, format?: string | null, version?: string | null): void;
    };
    fromBytes(bytes: Buffer | Uint8Array, password?: string | null): RawDocHandle;
    fromFile(path: string, password?: string | null): RawDocHandle;
  };
}

interface WasmModule {
  detectFormat(bytes: Uint8Array): string;
  WasmCadDocument: {
    new (version?: string | null): RawDocHandle;
    fromBytes(bytes: Uint8Array, password?: string | null): RawDocHandle;
  };
}

const hereDir = dirname(fileURLToPath(import.meta.url));
let cachedNative: NativeModule | null = null;
let cachedNodeWasm: WasmModule | null = null;

function nativeAddonCandidatePaths(): string[] {
  const pkgRoot = resolve(hereDir, "..");
  return [
    resolve(pkgRoot, "native", `cadx.${process.platform}-${process.arch}-msvc.node`),
    resolve(pkgRoot, "native", `cadx.${process.platform}-${process.arch}.node`),
    resolve(pkgRoot, "native", "cadx_napi.node"),
    resolve(pkgRoot, "native", "cadx_napi.dll"),
  ];
}

function loadNativeModule(): NativeModule | null {
  if (cachedNative) return cachedNative;
  if (typeof process === "undefined" || !process.versions) return null;
  try {
    const req = createRequire(import.meta.url);
    for (const candidate of nativeAddonCandidatePaths()) {
      if (existsSync(candidate)) {
        cachedNative = req(candidate) as NativeModule;
        return cachedNative;
      }
    }
  } catch {
    return null;
  }
  return null;
}

function loadWasmNodeModule(): WasmModule {
  if (cachedNodeWasm) return cachedNodeWasm;
  const wasmPath = resolve(hereDir, "..", "wasm", "web", "cadx_wasm_bg.wasm");
  initWasmSync({ module: readFileSync(wasmPath) });
  cachedNodeWasm = {
    detectFormat: wasmDetectFormat,
    WasmCadDocument: WebWasmCadDocument as unknown as WasmModule["WasmCadDocument"],
  };
  return cachedNodeWasm;
}

function resolveBackend(preferred: BackendKind): "native" | "wasm" {
  if (preferred === "native") {
    if (!loadNativeModule()) {
      throw new Error(
        `Native N-API addon not found. Checked: ${nativeAddonCandidatePaths().join(", ")}`,
      );
    }
    return "native";
  }
  if (preferred === "wasm") {
    return "wasm";
  }
  return loadNativeModule() ? "native" : "wasm";
}

function toBytes(input: Uint8Array | ArrayBuffer): Uint8Array {
  return input instanceof Uint8Array ? input : new Uint8Array(input);
}

/** Detects whether a buffer is DWG, ASCII DXF, or Binary DXF along with its version. */
export function initCadxWasm(): Promise<void> {
  return Promise.resolve();
}

export function detectFormat(
  input: Uint8Array | ArrayBuffer,
  backend: BackendKind = "auto",
): string {
  const bytes = toBytes(input);
  const chosen = resolveBackend(backend);
  if (chosen === "native") {
    const mod = loadNativeModule()!;
    return mod.detectFormat(Buffer.from(bytes));
  }
  return loadWasmNodeModule().detectFormat(bytes);
}

/**
 * Unified CAD document backed by either the native N-API addon (Bun/Node) or WebAssembly
 * (Browser/Bun/Node). Pass `backend` (`"auto" | "native" | "wasm"`) to control execution engine.
 */
export class CadDocument {
  private readonly raw: RawDocHandle;
  public readonly activeBackend: "native" | "wasm";

  private constructor(raw: RawDocHandle, activeBackend: "native" | "wasm") {
    this.raw = raw;
    this.activeBackend = activeBackend;
  }

  /** Creates a blank drawing document (`R2018` by default). */
  static create(
    version: CadVersionCode = "R2018",
    backend: BackendKind = "auto",
  ): CadDocument {
    const chosen = resolveBackend(backend);
    if (chosen === "native") {
      const mod = loadNativeModule()!;
      return new CadDocument(new mod.NativeCadDocument(version), "native");
    }
    const wasm = loadWasmNodeModule();
    return new CadDocument(new wasm.WasmCadDocument(version), "wasm");
  }

  /** Reads DWG (`R13`–`R2018`) or DXF (`R12`–`R2018`, ASCII or Binary) from bytes. */
  static fromBytes(
    input: Uint8Array | ArrayBuffer,
    options?: { password?: string; backend?: BackendKind },
  ): CadDocument {
    const bytes = toBytes(input);
    const chosen = resolveBackend(options?.backend ?? "auto");
    if (chosen === "native") {
      const mod = loadNativeModule()!;
      return new CadDocument(
        mod.NativeCadDocument.fromBytes(Buffer.from(bytes), options?.password ?? null),
        "native",
      );
    }
    const wasm = loadWasmNodeModule();
    return new CadDocument(
      wasm.WasmCadDocument.fromBytes(bytes, options?.password ?? null),
      "wasm",
    );
  }

  /** Reads a `.dwg` or `.dxf` file directly from disk (native N-API backend, falling back to WASM). */
  static async fromFile(
    path: string,
    options?: { password?: string; backend?: BackendKind },
  ): Promise<CadDocument> {
    const chosen = resolveBackend(options?.backend ?? "auto");
    if (chosen === "native") {
      const mod = loadNativeModule()!;
      return new CadDocument(
        mod.NativeCadDocument.fromFile(path, options?.password ?? null),
        "native",
      );
    }
    const { readFile } = await import("node:fs/promises");
    const buf = await readFile(path);
    return CadDocument.fromBytes(buf, { ...options, backend: "wasm" });
  }

  get version(): string {
    return this.raw.version;
  }

  get entityCount(): number {
    return this.raw.entityCount;
  }

  get layerCount(): number {
    return this.raw.layerCount;
  }

  layerNames(): string[] {
    return this.raw.layerNames();
  }

  addLayer(name: string, aci = 7): string {
    return this.raw.addLayer(name, aci);
  }

  addLine(
    start: [number, number, number],
    end: [number, number, number],
    layer?: string,
  ): string {
    return this.raw.addLine(start[0], start[1], start[2], end[0], end[1], end[2], layer ?? null);
  }

  addCircle(center: [number, number, number], radius: number, layer?: string): string {
    return this.raw.addCircle(center[0], center[1], center[2], radius, layer ?? null);
  }

  addArc(
    center: [number, number, number],
    radius: number,
    startRad: number,
    endRad: number,
    layer?: string,
  ): string {
    return this.raw.addArc(
      center[0],
      center[1],
      center[2],
      radius,
      startRad,
      endRad,
      layer ?? null,
    );
  }

  addLwPolyline(
    points: Array<[number, number]>,
    closed = true,
    layer?: string,
  ): string {
    const flat = new Float64Array(points.length * 2);
    for (let i = 0; i < points.length; i++) {
      flat[i * 2] = points[i][0];
      flat[i * 2 + 1] = points[i][1];
    }
    if (this.activeBackend === "native") {
      return this.raw.addLwPolyline(Array.from(flat), closed, layer ?? null);
    }
    return this.raw.addLwPolyline(flat, closed, layer ?? null);
  }

  addText(
    position: [number, number, number],
    text: string,
    height: number,
    layer?: string,
  ): string {
    return this.raw.addText(position[0], position[1], position[2], text, height, layer ?? null);
  }

  translateAll(dx: number, dy: number, dz = 0): void {
    this.raw.translateAll(dx, dy, dz);
  }

  scaleAll(sx: number, sy = sx, sz = sx): void {
    this.raw.scaleAll(sx, sy, sz);
  }

  rotateZAll(angleRad: number): void {
    this.raw.rotateZAll(angleRad);
  }

  transformAllMatrix(rowMajor16: number[] | Float64Array): void {
    if (this.activeBackend === "native") {
      this.raw.transformAllMatrix(Array.from(rowMajor16));
    } else {
      this.raw.transformAllMatrix(
        rowMajor16 instanceof Float64Array ? rowMajor16 : new Float64Array(rowMajor16),
      );
    }
  }

  explodeEntity(handleHex: string): string[] {
    return this.raw.explodeEntity(handleHex);
  }

  purge(): PurgeReport {
    return JSON.parse(this.raw.purge()) as PurgeReport;
  }

  audit(repair = false): AuditReport {
    return JSON.parse(this.raw.auditJson(repair)) as AuditReport;
  }

  summary(): DocumentSummary {
    return JSON.parse(this.raw.summaryJson()) as DocumentSummary;
  }

  entities(): unknown[] {
    return JSON.parse(this.raw.entitiesJson()) as unknown[];
  }

  tessellate(curveSegments?: number): unknown {
    return JSON.parse(this.raw.tessellateJson(curveSegments ?? null));
  }

  toSvg(options?: SvgExportOptions): string {
    return this.raw.toSvg(
      options?.lightBackground ?? null,
      options?.width ?? null,
      options?.height ?? null,
    );
  }

  toGeoJson(): string {
    return this.raw.toGeoJson();
  }

  listLayouts(): LayoutInfo[] {
    return JSON.parse(this.raw.listLayoutsJson()) as LayoutInfo[];
  }

  plot(options?: PlotOptions, ctbBytes?: Uint8Array): Uint8Array {
    const optsJson = options ? JSON.stringify(options) : null;
    const rawCtb = ctbBytes
      ? this.activeBackend === "native"
        ? Buffer.from(ctbBytes)
        : ctbBytes
      : null;
    return new Uint8Array(this.raw.plot(optsJson, rawCtb));
  }

  plotPdf(options?: Omit<PlotOptions, "format">, ctbBytes?: Uint8Array): Uint8Array {
    return this.plot({ ...options, format: "pdf" }, ctbBytes);
  }

  plotPng(options?: Omit<PlotOptions, "format">, ctbBytes?: Uint8Array): Uint8Array {
    return this.plot({ ...options, format: "png" }, ctbBytes);
  }

  plotSvg(options?: Omit<PlotOptions, "format">, ctbBytes?: Uint8Array): string {
    const bytes = this.plot({ ...options, format: "svg" }, ctbBytes);
    return new TextDecoder().decode(bytes);
  }

  plotHpgl2(options?: Omit<PlotOptions, "format">, ctbBytes?: Uint8Array): string {
    const bytes = this.plot({ ...options, format: "hpgl2" }, ctbBytes);
    return new TextDecoder().decode(bytes);
  }

  toDwg(version?: CadVersionCode): Uint8Array {
    return new Uint8Array(this.raw.toDwg(version ?? null));
  }

  toDwgEncrypted(password: string, version: CadVersionCode = "R2018"): Uint8Array {
    return new Uint8Array(this.raw.toDwgEncrypted(password, version));
  }

  toDxfAscii(version?: CadVersionCode): string {
    return this.raw.toDxfAscii(version ?? null);
  }

  toDxfBinary(version?: CadVersionCode): Uint8Array {
    return new Uint8Array(this.raw.toDxfBinary(version ?? null));
  }

  /** Frees underlying WASM memory immediately (optional; GC/N-API handles native). */
  dispose(): void {
    this.raw.free?.();
  }
}
