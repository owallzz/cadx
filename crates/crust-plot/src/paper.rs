//! Paper sizes, orientations, margins, plot areas, scales, and options.

use crate::ctb::PlotStyleTable;
use crate::error::{PlotError, PlotResult};
use crust_core::math::Point2;
use serde::{Deserialize, Serialize};

/// Standard ISO, ANSI, ARCH, and custom paper sizes (dimensions in millimeters).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub enum PaperSize {
    A0,
    A1,
    A2,
    A3,
    #[default]
    A4,
    AnsiA,
    AnsiB,
    AnsiC,
    AnsiD,
    AnsiE,
    ArchA,
    ArchB,
    ArchC,
    ArchD,
    ArchE,
    ArchE1,
    Custom {
        width_mm: f64,
        height_mm: f64,
    },
}

impl PaperSize {
    /// Returns portrait `(width_mm, height_mm)` dimensions for the paper size.
    pub fn dimensions_mm(self) -> (f64, f64) {
        match self {
            Self::A0 => (841.0, 1189.0),
            Self::A1 => (594.0, 841.0),
            Self::A2 => (420.0, 594.0),
            Self::A3 => (297.0, 420.0),
            Self::A4 => (210.0, 297.0),
            Self::AnsiA => (215.9, 279.4),
            Self::AnsiB => (279.4, 431.8),
            Self::AnsiC => (431.8, 558.8),
            Self::AnsiD => (558.8, 863.6),
            Self::AnsiE => (863.6, 1117.6),
            Self::ArchA => (228.6, 304.8),
            Self::ArchB => (304.8, 457.2),
            Self::ArchC => (457.2, 609.6),
            Self::ArchD => (609.6, 914.4),
            Self::ArchE => (914.4, 1219.2),
            Self::ArchE1 => (762.0, 1066.8),
            Self::Custom {
                width_mm,
                height_mm,
            } => (width_mm.max(10.0), height_mm.max(10.0)),
        }
    }

    /// Parses a paper size name (e.g. `"A4"`, `"ISO A3"`, `"ANSI D"`, `"LETTER"`, `"297x210"`, `"11x8.5in"`).
    pub fn from_name(name: &str) -> PlotResult<Self> {
        let norm = name
            .trim()
            .to_ascii_uppercase()
            .replace("ISO_", "")
            .replace("ISO ", "")
            .replace(['_', '-', ' '], "");
        match norm.as_str() {
            "A0" => Ok(Self::A0),
            "A1" => Ok(Self::A1),
            "A2" => Ok(Self::A2),
            "A3" => Ok(Self::A3),
            "A4" => Ok(Self::A4),
            "ANSIA" | "LETTER" => Ok(Self::AnsiA),
            "ANSIB" | "TABLOID" | "LEDGER" => Ok(Self::AnsiB),
            "ANSIC" => Ok(Self::AnsiC),
            "ANSID" => Ok(Self::AnsiD),
            "ANSIE" => Ok(Self::AnsiE),
            "ARCHA" => Ok(Self::ArchA),
            "ARCHB" => Ok(Self::ArchB),
            "ARCHC" => Ok(Self::ArchC),
            "ARCHD" => Ok(Self::ArchD),
            "ARCHE" => Ok(Self::ArchE),
            "ARCHE1" => Ok(Self::ArchE1),
            _ => {
                // Check `<w>x<h>` with optional `mm` or `in` suffix
                let raw = name.trim().to_ascii_lowercase();
                let is_inches = raw.ends_with("in");
                let cleaned = raw
                    .trim_end_matches("mm")
                    .trim_end_matches("in")
                    .trim();
                if let Some((w_s, h_s)) = cleaned.split_once('x').or_else(|| cleaned.split_once('*'))
                {
                    let w: f64 = w_s.trim().parse().map_err(|_| {
                        PlotError::InvalidOptions(format!("invalid paper size '{name}'"))
                    })?;
                    let h: f64 = h_s.trim().parse().map_err(|_| {
                        PlotError::InvalidOptions(format!("invalid paper size '{name}'"))
                    })?;
                    let factor = if is_inches { 25.4 } else { 1.0 };
                    let width_mm = w * factor;
                    let height_mm = h * factor;
                    if !width_mm.is_finite()
                        || !height_mm.is_finite()
                        || width_mm <= 0.0
                        || height_mm <= 0.0
                    {
                        return Err(PlotError::InvalidOptions(format!(
                            "non-positive custom paper dimensions '{name}'"
                        )));
                    }
                    return Ok(Self::Custom {
                        width_mm,
                        height_mm,
                    });
                }
                Err(PlotError::InvalidOptions(format!(
                    "unknown paper size '{name}'"
                )))
            }
        }
    }
}

/// Sheet orientation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Orientation {
    Portrait,
    Landscape,
    #[default]
    Auto,
}

impl Orientation {
    /// Resolves `(sheet_w_mm, sheet_h_mm)` given base paper dimensions and content aspect `(content_w, content_h)`.
    pub fn resolve_dimensions(self, w_mm: f64, h_mm: f64, content_w: f64, content_h: f64) -> (f64, f64) {
        let short = w_mm.min(h_mm);
        let long = w_mm.max(h_mm);
        match self {
            Self::Portrait => (short, long),
            Self::Landscape => (long, short),
            Self::Auto => {
                if content_w >= content_h {
                    (long, short)
                } else {
                    (short, long)
                }
            }
        }
    }

    pub fn from_str_name(s: &str) -> PlotResult<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "portrait" | "p" => Ok(Self::Portrait),
            "landscape" | "l" => Ok(Self::Landscape),
            "auto" => Ok(Self::Auto),
            _ => Err(PlotError::InvalidOptions(format!(
                "invalid orientation '{s}' (expected auto, portrait, or landscape)"
            ))),
        }
    }
}

/// Physical paper margins in millimeters.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Margins {
    pub top_mm: f64,
    pub right_mm: f64,
    pub bottom_mm: f64,
    pub left_mm: f64,
}

impl Default for Margins {
    fn default() -> Self {
        Self::uniform(10.0)
    }
}

impl Margins {
    /// Creates uniform margins on all four sides.
    pub const fn uniform(mm: f64) -> Self {
        Self {
            top_mm: mm,
            right_mm: mm,
            bottom_mm: mm,
            left_mm: mm,
        }
    }

    /// Zero margins (full-bleed).
    pub const fn none() -> Self {
        Self::uniform(0.0)
    }
}

/// Drawing region to map onto the printable sheet area.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub enum PlotArea {
    /// Fit to computed geometry extents.
    #[default]
    Extents,
    /// Map drawing `$LIMMIN..$LIMMAX` (or layout limits).
    Limits,
    /// Map an explicit rectangular window in drawing coordinates.
    Window { min: Point2, max: Point2 },
    /// Map the paper space layout bounds (`0..paper_w x 0..paper_h` or plot settings).
    Layout,
}

/// Plot scaling ratio (`mm on paper : drawing units`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub enum PlotScale {
    /// Uniformly scale the plot area to fill the printable sheet area.
    #[default]
    FitToPaper,
    /// Explicit scale ratio `paper_mm / drawing_units` (e.g. `1:100` -> `paper_mm: 1.0, drawing_units: 100.0`).
    Custom { paper_mm: f64, drawing_units: f64 },
}

impl PlotScale {
    /// Parses `"fit"`, `"1:100"`, `"1=50"`, or a positive decimal factor like `"0.01"`.
    pub fn from_str_spec(s: &str) -> PlotResult<Self> {
        let trim = s.trim();
        if trim.eq_ignore_ascii_case("fit") || trim.eq_ignore_ascii_case("fittopaper") {
            return Ok(Self::FitToPaper);
        }
        if let Some((a, b)) = trim.split_once(':').or_else(|| trim.split_once('=')) {
            let num: f64 = a.trim().parse().map_err(|_| {
                PlotError::InvalidOptions(format!("invalid scale numerator in '{s}'"))
            })?;
            let den: f64 = b.trim().parse().map_err(|_| {
                PlotError::InvalidOptions(format!("invalid scale denominator in '{s}'"))
            })?;
            if num <= 0.0 || den <= 0.0 || !num.is_finite() || !den.is_finite() {
                return Err(PlotError::InvalidOptions(format!(
                    "non-positive scale '{s}'"
                )));
            }
            return Ok(Self::Custom {
                paper_mm: num,
                drawing_units: den,
            });
        }
        let val: f64 = trim
            .parse()
            .map_err(|_| PlotError::InvalidOptions(format!("invalid plot scale '{s}'")))?;
        if val <= 0.0 || !val.is_finite() {
            return Err(PlotError::InvalidOptions(format!(
                "non-positive plot scale '{s}'"
            )));
        }
        Ok(Self::Custom {
            paper_mm: val,
            drawing_units: 1.0,
        })
    }

    /// Computes effective `mm per drawing unit`.
    pub fn resolve_mm_per_unit(self, area_w: f64, area_h: f64, printable_w: f64, printable_h: f64) -> f64 {
        match self {
            Self::FitToPaper => {
                let sw = if area_w > 1e-12 {
                    printable_w / area_w
                } else {
                    1.0
                };
                let sh = if area_h > 1e-12 {
                    printable_h / area_h
                } else {
                    1.0
                };
                sw.min(sh).max(1e-9)
            }
            Self::Custom {
                paper_mm,
                drawing_units,
            } => (paper_mm / drawing_units).max(1e-9),
        }
    }
}

/// Which drawing space(s) or layout(s) to plot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PlotTarget {
    /// Plot `*Model_Space`.
    #[default]
    ModelSpace,
    /// Plot a specific Paper Space (or Model) layout by name.
    Layout(String),
    /// Plot the document's active layout (`$TILEMODE` / active tab).
    ActiveLayout,
    /// Plot Model Space or every non-empty Paper Space layout (multi-page in PDF/HP-GL/2).
    AllLayouts,
}

/// Output backend format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PlotOutputFormat {
    #[default]
    Pdf,
    Png,
    Svg,
    Hpgl2,
}

impl PlotOutputFormat {
    /// Canonical file extension (without leading dot).
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Png => "png",
            Self::Svg => "svg",
            Self::Hpgl2 => "plt",
        }
    }

    /// Parses format string or extension (`"pdf"`, `"png"`, `"svg"`, `"hpgl"`, `"hpgl2"`, `"plt"`).
    pub fn from_str_name(s: &str) -> PlotResult<Self> {
        match s.trim().to_ascii_lowercase().trim_start_matches('.') {
            "pdf" => Ok(Self::Pdf),
            "png" => Ok(Self::Png),
            "svg" => Ok(Self::Svg),
            "hpgl" | "hpgl2" | "hp-gl/2" | "plt" | "hpg" => Ok(Self::Hpgl2),
            _ => Err(PlotError::InvalidOptions(format!(
                "unsupported plot format '{s}' (expected pdf, png, svg, or hpgl2)"
            ))),
        }
    }
}

/// Full configuration controlling CAD plotting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlotOptions {
    pub target: PlotTarget,
    pub format: PlotOutputFormat,
    pub paper: PaperSize,
    pub orientation: Orientation,
    pub margins: Margins,
    pub area: PlotArea,
    pub scale: PlotScale,
    pub center_plot: bool,
    pub dpi: u32,
    pub background: [u8; 4],
    pub plot_style_preset: Option<String>,
    pub plot_style_table: Option<PlotStyleTable>,
    pub lineweight_scale: f64,
    pub plot_lineweights: bool,
    pub plot_transparency: bool,
    pub plot_upside_down: bool,
    pub default_lineweight_mm: f64,
    pub curve_segments: usize,
    pub show_viewport_borders: bool,
}

impl Default for PlotOptions {
    fn default() -> Self {
        Self {
            target: PlotTarget::ModelSpace,
            format: PlotOutputFormat::Pdf,
            paper: PaperSize::A4,
            orientation: Orientation::Auto,
            margins: Margins::default(),
            area: PlotArea::Extents,
            scale: PlotScale::FitToPaper,
            center_plot: true,
            dpi: 300,
            background: [255, 255, 255, 255],
            plot_style_preset: None,
            plot_style_table: None,
            lineweight_scale: 1.0,
            plot_lineweights: true,
            plot_transparency: true,
            plot_upside_down: false,
            default_lineweight_mm: 0.25,
            curve_segments: 64,
            show_viewport_borders: true,
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum MarginsInput {
    Uniform(f64),
    Array([f64; 4]),
    Struct(Margins),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum BackgroundInput {
    Hex(String),
    Rgba([u8; 4]),
    Rgb([u8; 3]),
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct PlotOptionsJsonDto {
    format: Option<String>,
    paper: Option<String>,
    orientation: Option<String>,
    margins: Option<MarginsInput>,
    layout: Option<String>,
    #[serde(alias = "allLayouts")]
    all_layouts: Option<bool>,
    scale: Option<String>,
    area: Option<String>,
    window: Option<[f64; 4]>,
    #[serde(alias = "centerPlot")]
    center_plot: Option<bool>,
    dpi: Option<u32>,
    background: Option<BackgroundInput>,
    #[serde(
        alias = "plotStyle",
        alias = "plot_style_preset",
        alias = "plotStylePreset",
        alias = "ctb"
    )]
    plot_style: Option<String>,
    #[serde(alias = "lineweightScale")]
    lineweight_scale: Option<f64>,
    #[serde(alias = "plotLineweights")]
    plot_lineweights: Option<bool>,
    #[serde(alias = "plotTransparency")]
    plot_transparency: Option<bool>,
    #[serde(alias = "plotUpsideDown")]
    plot_upside_down: Option<bool>,
    #[serde(alias = "defaultLineweightMm")]
    default_lineweight_mm: Option<f64>,
    #[serde(alias = "curveSegments")]
    curve_segments: Option<usize>,
    #[serde(alias = "showViewportBorders")]
    show_viewport_borders: Option<bool>,
}

impl PlotOptions {
    /// Parses a JSON options object accepting both `snake_case` and `camelCase` field names.
    pub fn from_json(json: &str) -> PlotResult<Self> {
        let dto: PlotOptionsJsonDto = serde_json::from_str(json)
            .map_err(|e| PlotError::InvalidOptions(format!("invalid plot options JSON: {e}")))?;
        let mut opts = Self::default();

        if let Some(fmt) = dto.format {
            opts.format = PlotOutputFormat::from_str_name(&fmt)?;
        }
        if let Some(paper) = dto.paper {
            opts.paper = PaperSize::from_name(&paper)?;
        }
        if let Some(ori) = dto.orientation {
            opts.orientation = Orientation::from_str_name(&ori)?;
        }
        if let Some(m) = dto.margins {
            opts.margins = match m {
                MarginsInput::Uniform(v) => validate_margins(Margins::uniform(v))?,
                MarginsInput::Array([t, r, b, l]) => validate_margins(Margins {
                    top_mm: t,
                    right_mm: r,
                    bottom_mm: b,
                    left_mm: l,
                })?,
                MarginsInput::Struct(ms) => validate_margins(ms)?,
            };
        }
        if dto.all_layouts == Some(true) {
            opts.target = PlotTarget::AllLayouts;
        } else if let Some(layout) = dto.layout {
            let trimmed = layout.trim();
            if trimmed.eq_ignore_ascii_case("active") {
                opts.target = PlotTarget::ActiveLayout;
            } else if trimmed.eq_ignore_ascii_case("all") {
                opts.target = PlotTarget::AllLayouts;
            } else if trimmed.eq_ignore_ascii_case("model")
                || trimmed.eq_ignore_ascii_case("*Model_Space")
            {
                opts.target = PlotTarget::ModelSpace;
            } else if !trimmed.is_empty() {
                opts.target = PlotTarget::Layout(trimmed.to_string());
            }
        }
        if let Some(scale) = dto.scale {
            opts.scale = PlotScale::from_str_spec(&scale)?;
        }
        if let Some([x1, y1, x2, y2]) = dto.window {
            if !x1.is_finite() || !y1.is_finite() || !x2.is_finite() || !y2.is_finite() {
                return Err(PlotError::InvalidOptions(
                    "window coordinates must be finite".into(),
                ));
            }
            opts.area = PlotArea::Window {
                min: Point2::new(x1.min(x2), y1.min(y2)),
                max: Point2::new(x1.max(x2), y1.max(y2)),
            };
        } else if let Some(area) = dto.area {
            opts.area = match area.trim().to_ascii_lowercase().as_str() {
                "extents" => PlotArea::Extents,
                "limits" => PlotArea::Limits,
                "layout" => PlotArea::Layout,
                _ => {
                    return Err(PlotError::InvalidOptions(format!(
                        "invalid plot area '{area}' (expected extents, limits, or layout)"
                    )))
                }
            };
        }
        if let Some(c) = dto.center_plot {
            opts.center_plot = c;
        }
        if let Some(dpi) = dto.dpi {
            if dpi == 0 {
                return Err(PlotError::InvalidOptions(
                    "DPI must be greater than zero".into(),
                ));
            }
            opts.dpi = dpi;
        }
        if let Some(bg) = dto.background {
            opts.background = match bg {
                BackgroundInput::Hex(s) => parse_hex_color(&s)?,
                BackgroundInput::Rgba(c) => c,
                BackgroundInput::Rgb([r, g, b]) => [r, g, b, 255],
            };
        }
        if let Some(ps) = dto.plot_style {
            let trimmed = ps.trim();
            if !trimmed.is_empty() {
                opts.plot_style_preset = Some(trimmed.to_string());
            }
        }
        if let Some(lws) = dto.lineweight_scale {
            if !lws.is_finite() || lws <= 0.0 {
                return Err(PlotError::InvalidOptions(
                    "lineweight_scale must be finite and positive".into(),
                ));
            }
            opts.lineweight_scale = lws;
        }
        if let Some(plw) = dto.plot_lineweights {
            opts.plot_lineweights = plw;
        }
        if let Some(pt) = dto.plot_transparency {
            opts.plot_transparency = pt;
        }
        if let Some(ud) = dto.plot_upside_down {
            opts.plot_upside_down = ud;
        }
        if let Some(dlw) = dto.default_lineweight_mm {
            if !dlw.is_finite() || dlw < 0.0 {
                return Err(PlotError::InvalidOptions(
                    "default_lineweight_mm must be finite and non-negative".into(),
                ));
            }
            opts.default_lineweight_mm = dlw;
        }
        if let Some(cs) = dto.curve_segments {
            opts.curve_segments = cs.clamp(4, 1024);
        }
        if let Some(svb) = dto.show_viewport_borders {
            opts.show_viewport_borders = svb;
        }

        Ok(opts)
    }

    /// Parses optional JSON plot options and optional `.ctb`/`.stb` bytes into [`PlotOptions`].
    pub fn from_json_with_ctb(json: Option<&str>, ctb_bytes: Option<&[u8]>) -> PlotResult<Self> {
        let mut opts = match json {
            Some(s) if !s.trim().is_empty() => Self::from_json(s)?,
            _ => Self::default(),
        };
        if let Some(bytes) = ctb_bytes {
            if !bytes.is_empty() {
                opts.plot_style_table = Some(PlotStyleTable::from_bytes(bytes)?);
            }
        }
        Ok(opts)
    }
}

fn validate_margins(m: Margins) -> PlotResult<Margins> {
    for v in [m.top_mm, m.right_mm, m.bottom_mm, m.left_mm] {
        if !v.is_finite() || v < 0.0 {
            return Err(PlotError::InvalidOptions(
                "margins must be finite and non-negative".into(),
            ));
        }
    }
    Ok(m)
}

/// Parses a hex RGBA/RGB string like `"#FFFFFF"` or `"#1A1A1AFF"` into `[r, g, b, a]`.
pub fn parse_hex_color(hex: &str) -> PlotResult<[u8; 4]> {
    let s = hex.trim().trim_start_matches('#');
    match s.len() {
        6 => {
            let r = u8::from_str_radix(&s[0..2], 16)
                .map_err(|_| PlotError::InvalidOptions(format!("invalid hex color '{hex}'")))?;
            let g = u8::from_str_radix(&s[2..4], 16)
                .map_err(|_| PlotError::InvalidOptions(format!("invalid hex color '{hex}'")))?;
            let b = u8::from_str_radix(&s[4..6], 16)
                .map_err(|_| PlotError::InvalidOptions(format!("invalid hex color '{hex}'")))?;
            Ok([r, g, b, 255])
        }
        8 => {
            let r = u8::from_str_radix(&s[0..2], 16)
                .map_err(|_| PlotError::InvalidOptions(format!("invalid hex color '{hex}'")))?;
            let g = u8::from_str_radix(&s[2..4], 16)
                .map_err(|_| PlotError::InvalidOptions(format!("invalid hex color '{hex}'")))?;
            let b = u8::from_str_radix(&s[4..6], 16)
                .map_err(|_| PlotError::InvalidOptions(format!("invalid hex color '{hex}'")))?;
            let a = u8::from_str_radix(&s[6..8], 16)
                .map_err(|_| PlotError::InvalidOptions(format!("invalid hex color '{hex}'")))?;
            Ok([r, g, b, a])
        }
        _ => Err(PlotError::InvalidOptions(format!(
            "invalid hex color '{hex}' (expected #RRGGBB or #RRGGBBAA)"
        ))),
    }
}
