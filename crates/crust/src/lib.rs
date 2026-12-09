//! Unified ergonomic Rust library for reading, manipulating, auditing, tessellating,
//! and writing AutoCAD **DWG** (`R13`–`R2018`) and **DXF** (`R12`–`R2018`, ASCII & Binary) files.
//!
//! # Quick Start
//! ```no_run
//! use crust::prelude::*;
//!
//! let mut doc = Document::new(CadVersion::R2018);
//! doc.model_space_mut()
//!     .add_line((0.0, 0.0, 0.0), (100.0, 50.0, 0.0))
//!     .layer("WALLS")
//!     .color(Color::RED);
//!
//! let dwg_bytes = crust::write_bytes(&doc, crust::FileFormat::Dwg(CadVersion::R2018)).unwrap();
//! let parsed = crust::read_bytes(&dwg_bytes, &ReadOptions::lenient()).unwrap();
//! assert_eq!(parsed.document.model_space().len(), 1);
//! ```

pub use crust_core::{
    classes, codepage, document, entities, error, export, handle, header, math, objects, prelude,
    style, tables, tessellate, version, xdata,
};
pub use crust_core::{
    AuditReport, CadError, CadVersion, Color, Diagnostic, Document, Handle, LineWeight, Mat4, Ocs,
    Point2, Point3, PurgeReport, ReadMode, ReadOptions, ReadResult, Result, Severity, SpaceMut,
    SpaceRef, Transparency, Vec2, Vec3,
};
pub use crust_core::export::{to_geojson, to_svg, SvgOptions};
pub use crust_core::tessellate::{
    tessellate_document, TessellatedMesh, TessellatedPath, TessellatedScene, TessellationOptions,
};
pub use crust_dwg::{
    detect_dwg_version, inspect_dwg_containers, read_dwg, write_dwg, write_dwg_encrypted,
    write_dwg_version, DwgContainer,
};
pub use crust_dxf::{
    is_binary_dxf, read_dxf, read_dxf_str, write_dxf_ascii, write_dxf_ascii_bytes,
    write_dxf_binary,
};

pub use crust_dwg as dwg;
pub use crust_dxf as dxf;

#[cfg(feature = "plot")]
pub use crust_plot as plot;
#[cfg(feature = "plot")]
pub use crust_plot::{
    list_layouts, plot_document, plot_pages_to_png, plot_pages_to_svg, plot_to_hpgl2, plot_to_pdf,
    plot_to_png, plot_to_svg, LayoutInfo, Margins, Orientation, PaperSize, PlotArea, PlotError,
    PlotOptions, PlotOutputFormat, PlotResult, PlotScale, PlotStyleTable, PlotTarget,
};

use std::fmt;
use std::fs;
use std::path::Path;

/// Exact CAD file serialization format and release version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileFormat {
    /// Binary DWG (`AC1012` / `R13` through `AC1032` / `R2018`).
    Dwg(CadVersion),
    /// Human-readable ASCII DXF (`AC1009` / `R12` through `AC1032` / `R2018`).
    DxfAscii(CadVersion),
    /// Compact Binary DXF (`AutoCAD Binary DXF`, `R12` through `R2018`).
    DxfBinary(CadVersion),
}

impl FileFormat {
    /// Returns the CAD release version targeted by this format.
    pub const fn version(self) -> CadVersion {
        match self {
            Self::Dwg(v) | Self::DxfAscii(v) | Self::DxfBinary(v) => v,
        }
    }

    /// Returns the canonical lowercase file extension (`"dwg"` or `"dxf"`).
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Dwg(_) => "dwg",
            Self::DxfAscii(_) | Self::DxfBinary(_) => "dxf",
        }
    }

    /// Returns `true` if the format is binary DWG.
    pub const fn is_dwg(self) -> bool {
        matches!(self, Self::Dwg(_))
    }

    /// Returns `true` if the format is ASCII or Binary DXF.
    pub const fn is_dxf(self) -> bool {
        !self.is_dwg()
    }

    /// Returns `true` if the format uses binary encoding (`Dwg` or `DxfBinary`).
    pub const fn is_binary(self) -> bool {
        matches!(self, Self::Dwg(_) | Self::DxfBinary(_))
    }
}

impl fmt::Display for FileFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Dwg(v) => write!(f, "DWG {}", v.display_name()),
            Self::DxfAscii(v) => write!(f, "DXF (ASCII) {}", v.display_name()),
            Self::DxfBinary(v) => write!(f, "DXF (Binary) {}", v.display_name()),
        }
    }
}

/// Inspects an in-memory CAD buffer to detect whether it is DWG, ASCII DXF, or Binary DXF
/// along with its AutoCAD format version.
pub fn detect_format(bytes: &[u8]) -> Result<FileFormat> {
    if bytes.len() >= 6 && bytes.starts_with(b"AC") {
        if let Ok(tag) = std::str::from_utf8(&bytes[0..6]) {
            if let Some(ver) = CadVersion::from_code(tag) {
                if ver.supports_dwg() {
                    return Ok(FileFormat::Dwg(ver));
                }
                return Err(CadError::UnsupportedVersion(format!(
                    "binary DWG {tag} is not supported (minimum DWG version is R13 / AC1012)"
                )));
            }
        }
    }

    if is_binary_dxf(bytes) {
        let ver = detect_binary_dxf_version(bytes).unwrap_or(CadVersion::R2018);
        return Ok(FileFormat::DxfBinary(ver));
    }

    let trimmed = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let probe_len = trimmed.len().min(65_536);
    let text_probe = String::from_utf8_lossy(&trimmed[..probe_len]);
    if looks_like_ascii_dxf(&text_probe) {
        let ver = detect_ascii_dxf_version(&text_probe).unwrap_or(CadVersion::R2018);
        return Ok(FileFormat::DxfAscii(ver));
    }

    Err(CadError::InvalidFormat(
        "unrecognized CAD file signature (expected DWG AC10xx, Binary DXF, or ASCII DXF SECTION)"
            .to_string(),
    ))
}

fn looks_like_ascii_dxf(probe: &str) -> bool {
    let mut lines = probe.lines().map(str::trim);
    let mut prev_was_zero = false;
    for line in lines.by_ref().take(64) {
        if prev_was_zero && line.eq_ignore_ascii_case("SECTION") {
            return true;
        }
        prev_was_zero = line == "0";
    }
    probe.contains("SECTION") && probe.contains("ENDSEC")
}

fn detect_ascii_dxf_version(probe: &str) -> Option<CadVersion> {
    let lines: Vec<&str> = probe.lines().map(str::trim).collect();
    for win in lines.windows(3) {
        if win[0] == "$ACADVER" && win[1] == "1" {
            if let Some(v) = CadVersion::from_code(win[2]) {
                return Some(v);
            }
        }
    }
    None
}

fn detect_binary_dxf_version(bytes: &[u8]) -> Option<CadVersion> {
    let sentinel = b"AutoCAD Binary DXF\r\n\x1a\0";
    let rest = bytes.get(sentinel.len()..)?;
    let probe = &rest[..rest.len().min(4096)];
    let needle = b"$ACADVER\0";
    let pos = probe.windows(needle.len()).position(|w| w == needle)?;
    let after = &probe[pos + needle.len()..];
    // Next pair: group code 1 (1 or 2 bytes) followed by NUL-terminated AC10xx string
    for skip in [1usize, 2usize] {
        if after.len() >= skip + 7 {
            let candidate = &after[skip..skip + 6];
            if candidate.starts_with(b"AC10") {
                if let Ok(s) = std::str::from_utf8(candidate) {
                    if let Some(v) = CadVersion::from_code(s) {
                        return Some(v);
                    }
                }
            }
        }
    }
    None
}

/// Detects the format of a CAD file on disk by reading its header.
pub fn detect_file_format(path: impl AsRef<Path>) -> Result<FileFormat> {
    let data = fs::read(path.as_ref())?;
    detect_format(&data)
}

/// Auto-detects format (DWG, ASCII DXF, or Binary DXF) and reads `bytes` into a [`Document`].
pub fn read_bytes(bytes: &[u8], opts: &ReadOptions) -> Result<ReadResult> {
    if bytes.len() > opts.max_file_size {
        return Err(CadError::LimitExceeded(format!(
            "CAD input size {} exceeds max_file_size {}",
            bytes.len(),
            opts.max_file_size
        )));
    }
    match detect_format(bytes)? {
        FileFormat::Dwg(_) => read_dwg(bytes, opts),
        FileFormat::DxfAscii(_) | FileFormat::DxfBinary(_) => read_dxf(bytes, opts),
    }
}

/// Reads a DWG or DXF file from `path`, auto-detecting the container format.
pub fn read_file(path: impl AsRef<Path>, opts: &ReadOptions) -> Result<ReadResult> {
    let meta_len = fs::metadata(path.as_ref())?.len() as usize;
    if meta_len > opts.max_file_size {
        return Err(CadError::LimitExceeded(format!(
            "file {} size {} exceeds max_file_size {}",
            path.as_ref().display(),
            meta_len,
            opts.max_file_size
        )));
    }
    let bytes = fs::read(path.as_ref())?;
    read_bytes(&bytes, opts)
}

/// Serializes `doc` into bytes in the requested [`FileFormat`].
pub fn write_bytes(doc: &Document, format: FileFormat) -> Result<Vec<u8>> {
    match format {
        FileFormat::Dwg(ver) => write_dwg_version(doc, ver),
        FileFormat::DxfAscii(ver) => Ok(write_dxf_ascii_bytes(doc, ver)),
        FileFormat::DxfBinary(ver) => Ok(write_dxf_binary(doc, ver)),
    }
}

/// Writes `doc` to `path` in the requested [`FileFormat`].
pub fn write_file(doc: &Document, path: impl AsRef<Path>, format: FileFormat) -> Result<()> {
    let bytes = write_bytes(doc, format)?;
    if let Some(parent) = path.as_ref().parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    fs::write(path.as_ref(), bytes)?;
    Ok(())
}

/// Converts raw CAD bytes (`DWG` or `DXF`) into any target [`FileFormat`].
pub fn convert_bytes(bytes: &[u8], target: FileFormat, opts: &ReadOptions) -> Result<Vec<u8>> {
    let parsed = read_bytes(bytes, opts)?;
    write_bytes(&parsed.document, target)
}

/// Converts an on-disk CAD file (`DWG` or `DXF`) into `output` in `target` format.
pub fn convert_file(
    input: impl AsRef<Path>,
    output: impl AsRef<Path>,
    target: FileFormat,
    opts: &ReadOptions,
) -> Result<()> {
    let parsed = read_file(input, opts)?;
    write_file(&parsed.document, output, target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;

    fn sample_doc() -> Document {
        let mut doc = Document::new(CadVersion::R2018);
        doc.ensure_layer("STRUCT", Color::GREEN);
        {
            let mut ms = doc.model_space_mut();
            ms.add_line((0.0, 0.0, 0.0), (50.0, 25.0, 0.0))
                .layer("STRUCT")
                .color(Color::BLUE);
            ms.add_circle((25.0, 12.5, 0.0), 8.0).layer("STRUCT");
            ms.add_lwpolyline(
                [
                    LwVertex::new(0.0, 0.0),
                    LwVertex::new(50.0, 0.0),
                    LwVertex::with_bulge(50.0, 25.0, 0.25),
                    LwVertex::new(0.0, 25.0),
                ],
                true,
            );
            ms.add_text((2.0, 2.0, 0.0), "Crust Facade", 2.5);
        }
        doc
    }

    #[test]
    fn detect_and_convert_across_all_three_container_formats() {
        let doc = sample_doc();

        let dwg = write_bytes(&doc, FileFormat::Dwg(CadVersion::R2018)).unwrap();
        assert_eq!(detect_format(&dwg).unwrap(), FileFormat::Dwg(CadVersion::R2018));

        let dxf_a = convert_bytes(
            &dwg,
            FileFormat::DxfAscii(CadVersion::R2013),
            &ReadOptions::strict(),
        )
        .unwrap();
        assert_eq!(
            detect_format(&dxf_a).unwrap(),
            FileFormat::DxfAscii(CadVersion::R2013)
        );

        let dxf_b = convert_bytes(
            &dxf_a,
            FileFormat::DxfBinary(CadVersion::R2000),
            &ReadOptions::strict(),
        )
        .unwrap();
        assert_eq!(
            detect_format(&dxf_b).unwrap(),
            FileFormat::DxfBinary(CadVersion::R2000)
        );

        let dwg_r14 = convert_bytes(
            &dxf_b,
            FileFormat::Dwg(CadVersion::R14),
            &ReadOptions::strict(),
        )
        .unwrap();
        assert_eq!(
            detect_format(&dwg_r14).unwrap(),
            FileFormat::Dwg(CadVersion::R14)
        );

        let round = read_bytes(&dwg_r14, &ReadOptions::strict()).unwrap();
        assert_eq!(round.document.model_space().len(), 4);
        assert!(round.document.layers.contains_name("STRUCT"));

        let svg = to_svg(&round.document, &SvgOptions::light_background());
        assert!(svg.contains("<svg"));
        let geo = to_geojson(&round.document, &TessellationOptions::default());
        assert!(geo.contains("FeatureCollection"));
    }

    #[test]
    fn encrypted_dwg_via_facade() {
        let doc = sample_doc();
        let enc = write_dwg_encrypted(&doc, CadVersion::R2018, "facade-secret").unwrap();
        assert_eq!(detect_format(&enc).unwrap(), FileFormat::Dwg(CadVersion::R2018));
        assert!(matches!(
            read_bytes(&enc, &ReadOptions::strict()),
            Err(CadError::InvalidPassword)
        ));
        let ok = read_bytes(&enc, &ReadOptions::strict().with_password("facade-secret")).unwrap();
        assert_eq!(ok.document.model_space().len(), 4);
    }
}
