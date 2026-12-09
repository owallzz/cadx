<img src="assets/icon.svg" width="64" height="64" alt="">

# crust

A pure-Rust library, CLI, and multi-language SDK for reading, manipulating, auditing, tessellating, plotting, and writing AutoCAD **DWG** and **DXF** drawings.

## Format & Version Support

| Format | Supported Versions | Features |
|---|---|---|
| **DWG** (binary) | `R13` (`AC1012`), `R14` (`AC1014`), `R2000` (`AC1015`), `R2004` (`AC1018`), `R2007` (`AC1021`), `R2010` (`AC1024`), `R2013` (`AC1027`), `R2018`–`R2026` (`AC1032`) | Bitstream codec (`CB`/`BD`/`DD`/`MC`/`MS`/`CMC`/`H`), R18/R21 LZ77 decompression & compression, Reed-Solomon `(255,251)` / `(255,239)` error recovery, RC4 + MD5 encryption (`R2004+` / `R2007+`), full symbol tables, entities, `XDATA`, `XRECORD`, `SummaryInfo`, `PreviewImage`, and `ACDSDATA` |
| **DXF (ASCII)** | `R12` (`AC1009`) through `R2018`–`R2026` (`AC1032`) | Codepage decoding & `\U+XXXX` handling pre-`R2007`, UTF-8 (`R2007+`), `R12` `LWPOLYLINE` downconversion to `POLYLINE`+`VERTEX`+`SEQEND`, `SAT` obfuscation, `THUMBNAILIMAGE`, and `ACDSDATA` |
| **DXF (Binary)** | `R12` (`AC1009`) through `R2018`–`R2026` (`AC1032`) | Compact binary `AutoCAD Binary DXF` 1-byte (`R12`) and 2-byte (`R13+`) group-code streams |

## Architecture

- [`crust-core`](crates/crust-core): Core CAD DOM (`Document`, `Header`, 9 `SymbolTable<T>` tables, `Entity` & `CadObject` arena, `Ocs`/`Mat4` 3D transforms, `Color` ACI/TrueColor/ColorBook, `purge`/`audit`, NURBS/spline/bulge/ear-clipping tessellation, SVG & GeoJSON exporters).
- [`crust-dxf`](crates/crust-dxf): ASCII and Binary DXF reader/writer (`R12`–`R2018`).
- [`crust-dwg`](crates/crust-dwg): Binary DWG reader/writer (`R13`–`R2018`) with physical section containers, Reed-Solomon decoding, LZ77 codecs, security/encryption, and section/object serializers.
- [`crust-plot`](crates/crust-plot): Pure-Rust, WASM-safe CAD plotting engine (`PDF 1.4`, `PNG`, `SVG`, `HP-GL/2`) supporting ISO/ANSI/ARCH/custom paper sizes, orientation & margins, `Fit` and `N:M` scales, Paper Space multi-viewport rectangular/polygonal clipping & frozen-layer overrides, binary/text `.ctb`/`.stb` plot style tables (`acad`, `monochrome`, `grayscale`, `screening`), linetype dash expansion, `HATCH` patterns, `WIPEOUT` masking, and an embedded Simplex stroke font.
- [`crust`](crates/crust): High-level unified facade with format auto-detection (`detect_format`, `read_bytes`, `read_file`, `write_bytes`, `write_file`, `convert_bytes`, `convert_file`, plus `plot_*` helpers).
- [`crust-cli`](crates/crust-cli): CLI tool (`crust`) with `inspect`, `convert`, `audit`, `plot`, `export-svg`, `export-geojson`, and `dump-dwg`.
- [`crust-wasm`](crates/crust-wasm) + [`crust-napi`](crates/crust-napi) + [`@crust-cad/ts`](packages/crust-ts): Unified TypeScript SDK targeting both WebAssembly (browser / Bun / Node, zero `SharedArrayBuffer` requirement) and native N-API v3 (Bun / Node).
- [`crust-ffi`](crates/crust-ffi): Panic-safe C ABI (`include/crust.h`) and header-only C++17 RAII wrapper (`include/crust.hpp`).
- [`crust-py`](crates/crust-py): Python PyO3 bindings (`crust-cad`) with type stubs (`.pyi`).

## Quick Start

### Rust

```rust
use crust::prelude::*;

fn main() -> Result<()> {
    let mut doc = Document::new(CadVersion::R2018);
    doc.ensure_layer("WALLS", Color::RED);

    {
        let mut ms = doc.model_space_mut();
        ms.add_line((0.0, 0.0, 0.0), (100.0, 0.0, 0.0)).layer("WALLS");
        ms.add_circle((50.0, 25.0, 0.0), 10.0).layer("WALLS");
    }

    let dwg_bytes = crust::write_bytes(&doc, crust::FileFormat::Dwg(CadVersion::R2018))?;
    let dxf_bytes = crust::convert_bytes(
        &dwg_bytes,
        crust::FileFormat::DxfAscii(CadVersion::R2013),
        &ReadOptions::lenient(),
    )?;

    let parsed = crust::read_bytes(&dxf_bytes, &ReadOptions::strict())?;
    let pdf_bytes = crust::plot_to_pdf(
        &parsed.document,
        &crust::PlotOptions {
            paper: crust::PaperSize::A4,
            orientation: crust::Orientation::Landscape,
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
crust inspect drawing.dwg --json
crust convert drawing.dwg output.dxf --version R2013
crust convert drawing.dxf encrypted.dwg --version R2018 --password secret
crust audit drawing.dwg --repair --out repaired.dwg
crust plot drawing.dwg -o sheet.pdf --paper A3 --orientation landscape --ctb monochrome
crust plot drawing.dwg -o preview.png --dpi 300 --layout Layout1
crust plot drawing.dwg -o sheet.svg --scale 1:100
crust plot drawing.dwg -o plot.plt --format hpgl2 --all-layouts
crust plot drawing.dwg --list-layouts
crust export-svg drawing.dwg --light -o drawing.svg
crust export-geojson drawing.dwg -o drawing.geojson
crust dump-dwg drawing.dwg --json
```

### TypeScript (Browser WASM & Bun / Node Native N-API)

```ts
import { CadDocument, detectFormat } from "@crust-cad/ts";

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
import { initCrustWasm, CadDocument } from "@crust-cad/ts/browser";

await initCrustWasm();
const doc = CadDocument.create("R2018");
doc.addCircle([0, 0, 0], 25);
const pdfBytes = doc.plotPdf({ paper: "A3" });
```

### C & C++17

```cpp
#include "crates/crust-ffi/include/crust.hpp"

int main() {
    crust::Document doc("R2018");
    doc.add_layer("BEAMS", 3);
    doc.add_line(0.0, 0.0, 0.0, 100.0, 50.0, 0.0, "BEAMS");
    auto dwg = doc.to_bytes(crust::Format::Dwg, "R2018");
    auto round = crust::Document::from_bytes(dwg);
    auto pdf = round.plot(R"({"format":"pdf","paper":"A4","plotStyle":"monochrome"})");
}
```

### Python (`crust-cad`)

```python
import json
from crust_cad import CadDocument

doc = CadDocument("R2018")
doc.add_layer("FRAME", aci=2)
doc.add_line((0.0, 0.0, 0.0), (100.0, 0.0, 0.0), layer="FRAME")
dwg_bytes = doc.to_dwg("R2018")
pdf_bytes = doc.plot(json.dumps({"format": "pdf", "paper": "A4"}))
```

## License

Dual-licensed under `MIT OR Apache-2.0`.
