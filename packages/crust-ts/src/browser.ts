import init, {
  detectFormat as wasmDetectFormat,
  initSync,
  type InitInput,
  type InitOutput,
  type SyncInitInput,
  WasmCadDocument,
} from "../wasm/web/crust_wasm.js";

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

let initialized: Promise<InitOutput> | null = null;
let syncInitialized = false;

/**
 * Initializes the WebAssembly module in browser environments (idempotent).
 * Does not require `SharedArrayBuffer` or Cross-Origin Isolation headers (`COOP`/`COEP`).
 */
export async function initCrustWasm(
  input?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>,
): Promise<InitOutput> {
  if (initialized) return initialized;
  initialized = init(input);
  await initialized;
  syncInitialized = true;
  return initialized;
}

/** Synchronous initialization helper when pre-fetched WASM bytes or `WebAssembly.Module` are ready. */
export function initCrustWasmSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput {
  const out = initSync(module);
  syncInitialized = true;
  return out;
}

function assertInitialized(): void {
  if (!syncInitialized) {
    throw new Error("Crust WASM not initialized. Call `await initCrustWasm()` first.");
  }
}

function toBytes(input: Uint8Array | ArrayBuffer): Uint8Array {
  return input instanceof Uint8Array ? input : new Uint8Array(input);
}

/** Detects whether a buffer is DWG, ASCII DXF, or Binary DXF along with its version. */
export function detectFormat(input: Uint8Array | ArrayBuffer): string {
  assertInitialized();
  return wasmDetectFormat(toBytes(input));
}

/**
 * Browser-safe WebAssembly CAD document class (`@crust-cad/ts` browser target).
 */
export class CadDocument {
  private readonly raw: WasmCadDocument;
  public readonly activeBackend = "wasm" as const;

  private constructor(raw: WasmCadDocument) {
    this.raw = raw;
  }

  /** Creates a blank drawing document (`R2018` by default). */
  static create(version: CadVersionCode = "R2018"): CadDocument {
    assertInitialized();
    return new CadDocument(new WasmCadDocument(version));
  }

  /** Reads DWG (`R13`–`R2018`) or DXF (`R12`–`R2018`, ASCII or Binary) from bytes. */
  static fromBytes(
    input: Uint8Array | ArrayBuffer,
    options?: { password?: string },
  ): CadDocument {
    assertInitialized();
    return new CadDocument(WasmCadDocument.fromBytes(toBytes(input), options?.password ?? null));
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

  addLwPolyline(points: Array<[number, number]>, closed = true, layer?: string): string {
    const flat = new Float64Array(points.length * 2);
    for (let i = 0; i < points.length; i++) {
      flat[i * 2] = points[i][0];
      flat[i * 2 + 1] = points[i][1];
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
    this.raw.transformAllMatrix(
      rowMajor16 instanceof Float64Array ? rowMajor16 : new Float64Array(rowMajor16),
    );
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
    return new Uint8Array(this.raw.plot(optsJson, ctbBytes ?? null));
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

  dispose(): void {
    this.raw.free();
  }
}
