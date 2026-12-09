import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CadDocument, detectFormat, type BackendKind } from "../src/index";

for (const backend of ["native", "wasm"] as const satisfies readonly BackendKind[]) {
  describe(`crust-ts (${backend} backend)`, () => {
    test("creates, mutates, transforms, exports, and round-trips DWG and DXF", () => {
      const doc = CadDocument.create("R2018", backend);
      expect(doc.activeBackend).toBe(backend);
      expect(doc.version).toBe("AC1032");

      doc.addLayer("STEEL", 1);
      doc.addLine([0, 0, 0], [100, 0, 0], "STEEL");
      doc.addCircle([50, 25, 0], 10, "STEEL");
      doc.addArc([20, 20, 0], 5, 0, Math.PI / 2, "STEEL");
      const polyHandle = doc.addLwPolyline(
        [
          [0, 0],
          [10, 0],
          [10, 10],
          [0, 10],
        ],
        true,
        "STEEL",
      );
      doc.addText([5, 5, 0], `Crust-${backend}`, 2.5, "STEEL");

      expect(doc.entityCount).toBe(5);
      expect(doc.layerNames()).toContain("STEEL");

      const exploded = doc.explodeEntity(polyHandle);
      expect(exploded.length).toBe(4);
      expect(doc.entityCount).toBe(8);

      doc.translateAll(10, 20, 0);
      const summary = doc.summary();
      expect(summary.model_space_count).toBe(8);
      expect(summary.bounds).not.toBeNull();

      // Round-trip through DWG R2018 and R14
      const dwg18 = doc.toDwg("R2018");
      expect(detectFormat(dwg18, backend)).toContain("DWG R2018");

      const dwg14 = doc.toDwg("R14");
      expect(detectFormat(dwg14, backend)).toContain("DWG R14");

      const dxfAscii = doc.toDxfAscii("R2013");
      expect(dxfAscii).toContain("AC1027");

      const dxfBin = doc.toDxfBinary("R2004");
      expect(detectFormat(dxfBin, backend)).toContain("DXF (Binary) R2004");

      const crossBackend: BackendKind = backend === "native" ? "wasm" : "native";
      const parsed = CadDocument.fromBytes(dwg18, { backend: crossBackend });
      expect(parsed.entityCount).toBe(8);
      expect(parsed.layerNames()).toContain("STEEL");

      const svg = parsed.toSvg({ lightBackground: true, width: 800, height: 600 });
      expect(svg).toContain("<svg");
      const geo = JSON.parse(parsed.toGeoJson());
      expect(geo.type).toBe("FeatureCollection");

      const audit = parsed.audit(true);
      expect(audit.errors_found).toBe(0);
      const purge = parsed.purge();
      expect(purge.layers_removed).toBe(0);

      const layouts = parsed.listLayouts();
      expect(layouts.some((l) => l.name === "Model")).toBe(true);

      const pdf = parsed.plotPdf({ paper: "A4", orientation: "landscape" });
      expect(new TextDecoder().decode(pdf.slice(0, 8))).toBe("%PDF-1.4");

      const png = parsed.plotPng({ dpi: 120, background: "#FFFFFF" });
      expect(png[0]).toBe(0x89);
      expect(png[1]).toBe(0x50);
      expect(png[2]).toBe(0x4e);
      expect(png[3]).toBe(0x47);

      const customCtb = new TextEncoder().encode(
        'description="TS Custom CTB"\nplot_style{\n  0{\n    name="Color_1"\n    color=0\n  }\n}\n',
      );
      const plottedSvg = parsed.plotSvg({ paper: "A4" }, customCtb);
      expect(plottedSvg).toContain("<svg");

      const hpgl = parsed.plotHpgl2({ paper: "A3" });
      expect(hpgl.startsWith("IN;")).toBe(true);

      parsed.dispose();
      doc.dispose();
    });

    test("supports password-encrypted DWG and file-based reads", async () => {
      const doc = CadDocument.create("R2018", backend);
      doc.addLine([0, 0, 0], [10, 10, 0]);
      const enc = doc.toDwgEncrypted("ts-secret-2026", "R2018");

      expect(() => CadDocument.fromBytes(enc, { backend })).toThrow();
      const dec = CadDocument.fromBytes(enc, { password: "ts-secret-2026", backend });
      expect(dec.entityCount).toBe(1);

      const dir = mkdtempSync(join(tmpdir(), "crust-ts-"));
      try {
        const filePath = join(dir, "sample.dwg");
        writeFileSync(filePath, dec.toDwg("R2018"));
        const fromDisk = await CadDocument.fromFile(filePath, { backend });
        expect(fromDisk.entityCount).toBe(1);
        fromDisk.dispose();
      } finally {
        rmSync(dir, { recursive: true, force: true });
      }

      dec.dispose();
      doc.dispose();
    });
  });
}
