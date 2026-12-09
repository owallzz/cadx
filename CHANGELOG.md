# Changelog

All notable changes to **cadx** will be documented in this file.

## [Unreleased]

## [0.1.0-rc.1] - 2026-12-08

### Added
- **Core DOM & Geometry (`cadx-core`)**: Complete AutoCAD `Document` model, 9 `SymbolTable<T>` tables, `Entity` & `CadObject` arena, `Ocs`/`Mat4` 3D transforms, ACI/TrueColor/ColorBook colors, `purge`/`audit`, NURBS/bulge/ear-clipping tessellation, SVG and GeoJSON exporters.
- **DXF & DWG Codecs (`cadx-dxf`, `cadx-dwg`)**: Full read/write support across ASCII DXF & Binary DXF (`R12`–`R2018`) and binary DWG (`R13`–`R2018`) including R18/R21 LZ77 compression, Reed-Solomon recovery, RC4 + MD5 encryption, `XDATA`, `XRECORD`, `SummaryInfo`, `PreviewImage`, and `ACDSDATA`.
- **CAD Plotting Engine (`cadx-plot`)**: Pure-Rust, WASM-safe plotting into vector PDF 1.4, antialiased PNG (`tiny-skia`), SVG, and HP-GL/2 with ISO/ANSI/ARCH/custom paper sizes, margins, `Fit` & `N:M` scales, Paper Space layout & multi-viewport clipping/frozen-layer overrides, binary/text `.ctb`/`.stb` plot styles (`acad`, `monochrome`, `grayscale`, `screening`), linetype dashes, `HATCH` patterns, `WIPEOUT` masking, and embedded Simplex stroke font.
- **CLI & Multi-Language SDKs (`cadx-cli`, `cadx-ts`, `cadx-ffi`, `cadx-py`)**: `cadx` CLI binary (`inspect`, `convert`, `audit`, `plot`, `export-svg`, `export-geojson`, `dump-dwg`), TypeScript SDK (`cadx` via N-API + WASM for Node/Bun/Browser), panic-safe C ABI & C++17 RAII wrapper, and Python `PyO3` bindings.
- **CI/CD & Release Automation**: Cross-platform CI matrix (Linux/macOS/Windows Rust, WASM/N-API/TS, C/C++17 FFI, Python `maturin`) and multi-registry release workflow targeting crates.io, npm, PyPI, and GitHub Releases.
