<img src="assets/icon.svg" width="64" height="64" alt="">

# cadx

A pure-Rust library, CLI, and multi-language SDK for reading, manipulating, auditing, tessellating, plotting, and writing AutoCAD **DWG** and **DXF** drawings.

## Format & Version Support

| Format | Supported Versions | Features |
|---|---|---|
| **DWG** (binary) | `R13` (`AC1012`), `R14` (`AC1014`), `R2000` (`AC1015`), `R2004` (`AC1018`), `R2007` (`AC1021`), `R2010` (`AC1024`), `R2013` (`AC1027`), `R2018`–`R2026` (`AC1032`) | Bitstream codec (`CB`/`BD`/`DD`/`MC`/`MS`/`CMC`/`H`), R18/R21 LZ77 decompression & compression, Reed-Solomon `(255,251)` / `(255,239)` error recovery, RC4 + MD5 encryption (`R2004+` / `R2007+`), full symbol tables, entities, `XDATA`, `XRECORD`, `SummaryInfo`, `PreviewImage`, and `ACDSDATA` |
| **DXF (ASCII)** | `R12` (`AC1009`) through `R2018`–`R2026` (`AC1032`) | Codepage decoding & `\U+XXXX` handling pre-`R2007`, UTF-8 (`R2007+`), `R12` `LWPOLYLINE` downconversion to `POLYLINE`+`VERTEX`+`SEQEND`, `SAT` obfuscation, `THUMBNAILIMAGE`, and `ACDSDATA` |
| **DXF (Binary)** | `R12` (`AC1009`) through `R2018`–`R2026` (`AC1032`) | Compact binary `AutoCAD Binary DXF` 1-byte (`R12`) and 2-byte (`R13+`) group-code streams |

## Architecture

- [`cadx-core`](crates/cadx-core): Core CAD DOM (`Document`, `Header`, 9 `SymbolTable<T>` tables, `Entity` & `CadObject` arena, `Ocs`/`Mat4` 3D transforms, `Color` ACI/TrueColor/ColorBook, `purge`/`audit`, NURBS/spline/bulge/ear-clipping tessellation, SVG & GeoJSON exporters).
- [`cadx-dxf`](crates/cadx-dxf): ASCII and Binary DXF reader/writer (`R12`–`R2018`).
- [`cadx-dwg`](crates/cadx-dwg): Binary DWG reader/writer (`R13`–`R2018`) with physical section containers, Reed-Solomon decoding, LZ77 codecs, security/encryption, and section/object serializers.
- [`cadx-plot`](crates/cadx-plot): Pure-Rust, WASM-safe CAD plotting engine (`PDF 1.4`, `PNG`, `SVG`, `HP-GL/2`) supporting ISO/ANSI/ARCH/custom paper sizes, orientation & margins, `Fit` and `N:M` scales, Paper Space multi-viewport rectangular/polygonal clipping & frozen-layer overrides, binary/text `.ctb`/`.stb` plot style tables (`acad`, `monochrome`, `grayscale`, `screening`), linetype dash expansion, `HATCH` patterns, `WIPEOUT` masking, and an embedded Simplex stroke font.
- [`cadx`](crates/cadx): High-level unified facade with format auto-detection (`detect_format`, `read_bytes`, `read_file`, `write_bytes`, `write_file`, `convert_bytes`, `convert_file`, plus `plot_*` helpers).
- [`cadx-cli`](crates/cadx-cli): CLI tool (`cadx`) with `inspect`, `convert`, `audit`, `plot`, `export-svg`, `export-geojson`, and `dump-dwg`.
- [`cadx-wasm`](crates/cadx-wasm) + [`cadx-napi`](crates/cadx-napi) + [`@owallzz/cadx` (npm)](packages/cadx-ts): Unified TypeScript SDK targeting both WebAssembly (browser / Bun / Node, zero `SharedArrayBuffer` requirement) and native N-API v3 (Bun / Node).
- [`cadx-ffi`](crates/cadx-ffi): Panic-safe C ABI (`include/cadx.h`) and header-only C++17 RAII wrapper (`include/cadx.hpp`).
- [`cadx-py`](crates/cadx-py): Python PyO3 bindings (`cadx`) with type stubs (`.pyi`).

## Quick Start

### Rust

```rust
use cadx::prelude::*;

fn main() -> Result<()> {
    let mut doc = Document::new(CadVersion::R2018);
    doc.ensure_layer("WALLS", Color::RED);

    {
        let mut ms = doc.model_space_mut();
        ms.add_line((0.0, 0.0, 0.0), (100.0, 0.0, 0.0)).layer("WALLS");
        ms.add_circle((50.0, 25.0, 0.0), 10.0).layer("WALLS");
    }

    let dwg_bytes = cadx::write_bytes(&doc, cadx::FileFormat::Dwg(CadVersion::R2018))?;
    let dxf_bytes = cadx::convert_bytes(
        &dwg_bytes,
        cadx::FileFormat::DxfAscii(CadVersion::R2013),
        &ReadOptions::lenient(),
    )?;

    let parsed = cadx::read_bytes(&dxf_bytes, &ReadOptions::strict())?;
    let pdf_bytes = cadx::plot_to_pdf(
        &parsed.document,
        &cadx::PlotOptions {
            paper: cadx::PaperSize::A4,
            orientation: cadx::Orientation::Landscape,
            plot_style_preset: Some("monochrome".into()),
            ..Default::default()
        },
    )?;
    println!("Entities: {}, PDF size: {}", parsed.document.entity_count(), pdf_bytes.len());
    Ok(())
}
```

### CLI

```sh
cadx inspect drawing.dwg --json
cadx convert drawing.dwg output.dxf --version R2013
cadx convert drawing.dxf encrypted.dwg --version R2018 --password secret
cadx audit drawing.dwg --repair --out repaired.dwg
cadx plot drawing.dwg -o sheet.pdf --paper A3 --orientation landscape --ctb monochrome
cadx plot drawing.dwg -o preview.png --dpi 300 --layout Layout1
cadx plot drawing.dwg -o sheet.svg --scale 1:100
cadx plot drawing.dwg -o plot.plt --format hpgl2 --all-layouts
cadx plot drawing.dwg --list-layouts
cadx export-svg drawing.dwg --light -o drawing.svg
cadx export-geojson drawing.dwg -o drawing.geojson
cadx dump-dwg drawing.dwg --json
```

### TypeScript (Browser WASM & Bun / Node Native N-API)

```ts
import { CadDocument, detectFormat } from "@owallzz/cadx";

// Uses native N-API automatically in Bun/Node, or pass backend: "wasm"
const doc = CadDocument.create("R2018", "auto");
doc.addLayer("STEEL", 1);
doc.addLine([0, 0, 0], [100, 50, 0], "STEEL");

const dwgBytes = doc.toDwg("R2018");
console.log(detectFormat(dwgBytes)); // "DWG R2018 (AC1032)"
const layouts = doc.listLayouts();
const pdfBytes = doc.plotPdf({ paper: "A4", orientation: "landscape", plotStyle: "monochrome" });
const pngBytes = doc.plotPng({ dpi: 150 });
```

For browser bundlers (no Node builtins, no `SharedArrayBuffer` required):

```ts
import { initCadxWasm, CadDocument } from "@owallzz/cadx/browser";

await initCadxWasm();
const doc = CadDocument.create("R2018");
doc.addCircle([0, 0, 0], 25);
const pdfBytes = doc.plotPdf({ paper: "A3" });
```

### C & C++17

```cpp
#include "crates/cadx-ffi/include/cadx.hpp"

int main() {
    cadx::Document doc("R2018");
    doc.add_layer("BEAMS", 3);
    doc.add_line(0.0, 0.0, 0.0, 100.0, 50.0, 0.0, "BEAMS");
    auto dwg = doc.to_bytes(cadx::Format::Dwg, "R2018");
    auto round = cadx::Document::from_bytes(dwg);
    auto pdf = round.plot(R"({"format":"pdf","paper":"A4","plotStyle":"monochrome"})");
}
```

### Python (`cadx`)

```python
import json
from cadx import CadDocument

doc = CadDocument("R2018")
doc.add_layer("FRAME", aci=2)
doc.add_line((0.0, 0.0, 0.0), (100.0, 0.0, 0.0), layer="FRAME")
dwg_bytes = doc.to_dwg("R2018")
pdf_bytes = doc.plot(json.dumps({"format": "pdf", "paper": "A4"}))
```

## License

Dual-licensed under `MIT OR Apache-2.0`.
