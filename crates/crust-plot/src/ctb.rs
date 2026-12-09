//! AutoCAD `.ctb` / `.stb` PIA plot style table parser, built-in presets, and pen resolver.

use crate::error::{PlotError, PlotResult};
use crust_core::style::{aci_to_rgb, nearest_aci, Color, DWG_LINEWEIGHT_TABLE};
use flate2::read::ZlibDecoder;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Read;

/// Line end cap style specified by a plot style entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EndCapStyle {
    Butt,
    Square,
    Round,
    Diamond,
    #[default]
    UseObject,
}

/// Corner join style specified by a plot style entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum JoinStyle {
    Miter,
    Bevel,
    Round,
    Diamond,
    #[default]
    UseObject,
}

/// Single pen configuration inside a `.ctb` or `.stb` table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlotStyleEntry {
    pub name: String,
    /// `None` means "Use object color".
    pub color: Option<[u8; 3]>,
    pub grayscale: bool,
    /// Screening percentage (`0..=100`). `100` = solid, `50` = 50% faded toward paper background.
    pub screening: u8,
    /// `None` means "Use object lineweight".
    pub lineweight_mm: Option<f64>,
    pub end_cap: EndCapStyle,
    pub join_style: JoinStyle,
    pub linetype_override: Option<u8>,
    pub adaptive_linetype: bool,
    pub fill_style: u8,
}

impl Default for PlotStyleEntry {
    fn default() -> Self {
        Self {
            name: String::new(),
            color: None,
            grayscale: false,
            screening: 100,
            lineweight_mm: None,
            end_cap: EndCapStyle::Round,
            join_style: JoinStyle::Round,
            linetype_override: None,
            adaptive_linetype: true,
            fill_style: 64,
        }
    }
}

/// Fully resolved stroke appearance passed to rendering backends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedPen {
    pub color: [u8; 3],
    pub opacity: f64,
    pub width_mm: f64,
    pub end_cap: EndCapStyle,
    pub join_style: JoinStyle,
}

/// Color-dependent (`.ctb`) or named (`.stb`) plot style table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlotStyleTable {
    pub is_stb: bool,
    pub description: String,
    /// 255 entries indexed by `aci - 1` (`0..255` -> ACI `1..=255`).
    pub aci_table: Vec<PlotStyleEntry>,
    pub named_styles: HashMap<String, PlotStyleEntry>,
    pub custom_lineweights_mm: Vec<f64>,
}

impl Default for PlotStyleTable {
    fn default() -> Self {
        Self::acad()
    }
}

impl PlotStyleTable {
    fn empty(is_stb: bool, description: impl Into<String>) -> Self {
        let mut aci_table = Vec::with_capacity(255);
        for i in 1..=255 {
            aci_table.push(PlotStyleEntry {
                name: format!("Color_{i}"),
                ..Default::default()
            });
        }
        Self {
            is_stb,
            description: description.into(),
            aci_table,
            named_styles: HashMap::new(),
            custom_lineweights_mm: standard_ctb_lineweights(),
        }
    }

    /// Preset matching `acad.ctb` (full object colors, object lineweights).
    pub fn acad() -> Self {
        Self::empty(false, "Full color object-based plot style table")
    }

    /// Preset matching `monochrome.ctb` (all ACI colors mapped to black).
    pub fn monochrome() -> Self {
        let mut tbl = Self::empty(false, "Monochrome black plot style table");
        for entry in &mut tbl.aci_table {
            entry.color = Some([0, 0, 0]);
        }
        tbl
    }

    /// Preset matching `grayscale.ctb` (all colors converted to luminance grayscale).
    pub fn grayscale() -> Self {
        let mut tbl = Self::empty(false, "Grayscale plot style table");
        for entry in &mut tbl.aci_table {
            entry.grayscale = true;
        }
        tbl
    }

    /// Screening preset blending all ACI colors toward background (`screening_pct` in `0..=100`).
    pub fn screening(pct: u8) -> Self {
        let clamped = pct.min(100);
        let mut tbl = Self::empty(false, format!("{clamped}% screened plot style table"));
        for entry in &mut tbl.aci_table {
            entry.screening = clamped;
        }
        tbl
    }

    /// Looks up a built-in preset by name (`"monochrome"`, `"monochrome.ctb"`, `"grayscale.ctb"`, `"acad.ctb"`, `"screening_50.ctb"`, etc.).
    pub fn preset(name: &str) -> Option<Self> {
        let lower = name.trim().to_ascii_lowercase();
        let base = lower.strip_suffix(".ctb").unwrap_or(&lower);
        match base {
            "acad" | "default" | "color" => Some(Self::acad()),
            "monochrome" | "mono" | "black" => Some(Self::monochrome()),
            "grayscale" | "greyscale" | "gray" | "grey" => Some(Self::grayscale()),
            "screening_100" | "screening100" => Some(Self::screening(100)),
            "screening_75" | "screening75" => Some(Self::screening(75)),
            "screening_50" | "screening50" => Some(Self::screening(50)),
            "screening_25" | "screening25" => Some(Self::screening(25)),
            _ => None,
        }
    }

    /// Parses an AutoCAD binary compressed (PIA/zlib) OR plain-text `.ctb` / `.stb` file.
    pub fn from_bytes(data: &[u8]) -> PlotResult<Self> {
        let text = decode_pia_bytes(data)?;
        parse_pia_text(&text)
    }

    /// Resolves an entity's final stroke color, opacity, width, cap, and join.
    #[allow(clippy::too_many_arguments)]
    pub fn resolve(
        &self,
        raw_rgb: [u8; 3],
        raw_color: Option<&Color>,
        entity_lw_mm: f64,
        plot_style_name: Option<&str>,
        bg: [u8; 3],
        plot_lineweights: bool,
        lw_scale: f64,
        default_lw_mm: f64,
    ) -> ResolvedPen {
        let entry = self.lookup_entry(raw_rgb, raw_color, plot_style_name);

        let mut base_rgb = raw_rgb;
        if let Some(c) = raw_color {
            base_rgb = match c {
                Color::Index(7) => contrast_color_for_bg(bg),
                Color::TrueColor { r, g, b } | Color::ColorBook { r, g, b, .. } => [*r, *g, *b],
                _ => {
                    if raw_rgb == [255, 255, 255] && is_light_bg(bg) {
                        [0, 0, 0]
                    } else {
                        raw_rgb
                    }
                }
            };
        } else if base_rgb == [255, 255, 255] && is_light_bg(bg) {
            base_rgb = [0, 0, 0];
        } else if base_rgb == [0, 0, 0] && !is_light_bg(bg) {
            base_rgb = [255, 255, 255];
        }

        let mut rgb = entry.and_then(|e| e.color).unwrap_or(base_rgb);

        if entry.is_some_and(|e| e.grayscale) {
            let luma = (0.299 * f64::from(rgb[0])
                + 0.587 * f64::from(rgb[1])
                + 0.114 * f64::from(rgb[2]))
            .round()
            .clamp(0.0, 255.0) as u8;
            rgb = [luma, luma, luma];
        }

        let screening = entry.map_or(100, |e| e.screening.min(100));
        if screening < 100 {
            let f = f64::from(screening) / 100.0;
            rgb = [
                lerp_u8(bg[0], rgb[0], f),
                lerp_u8(bg[1], rgb[1], f),
                lerp_u8(bg[2], rgb[2], f),
            ];
        }

        let raw_width = if !plot_lineweights {
            default_lw_mm
        } else {
            entry
                .and_then(|e| e.lineweight_mm)
                .unwrap_or(entity_lw_mm)
                .max(0.05)
        };
        let width_mm = (raw_width * lw_scale.max(0.05)).max(0.05);

        ResolvedPen {
            color: rgb,
            opacity: 1.0,
            width_mm,
            end_cap: entry.map_or(EndCapStyle::Round, |e| e.end_cap),
            join_style: entry.map_or(JoinStyle::Round, |e| e.join_style),
        }
    }

    fn lookup_entry(
        &self,
        raw_rgb: [u8; 3],
        raw_color: Option<&Color>,
        plot_style_name: Option<&str>,
    ) -> Option<&PlotStyleEntry> {
        if self.is_stb {
            if let Some(name) = plot_style_name {
                if let Some(e) = self.named_styles.get(name) {
                    return Some(e);
                }
                let lower = name.to_ascii_lowercase();
                for (k, v) in &self.named_styles {
                    if k.to_ascii_lowercase() == lower {
                        return Some(v);
                    }
                }
            }
            return self.named_styles.values().next();
        }

        // CTB lookup by ACI index
        let aci = match raw_color {
            Some(Color::Index(i)) if (1..=255).contains(i) => *i,
            _ => nearest_aci(raw_rgb[0], raw_rgb[1], raw_rgb[2]),
        };
        self.aci_table.get(usize::from(aci.saturating_sub(1)))
    }
}

fn standard_ctb_lineweights() -> Vec<f64> {
    let mut out = vec![0.0];
    for &w in &DWG_LINEWEIGHT_TABLE {
        out.push(f64::from(w) / 100.0);
    }
    out
}

fn is_light_bg(bg: [u8; 3]) -> bool {
    let luma = 0.299 * f64::from(bg[0]) + 0.587 * f64::from(bg[1]) + 0.114 * f64::from(bg[2]);
    luma >= 128.0
}

fn contrast_color_for_bg(bg: [u8; 3]) -> [u8; 3] {
    if is_light_bg(bg) {
        [0, 0, 0]
    } else {
        [255, 255, 255]
    }
}

fn lerp_u8(a: u8, b: u8, t: f64) -> u8 {
    (f64::from(a) + (f64::from(b) - f64::from(a)) * t)
        .round()
        .clamp(0.0, 255.0) as u8
}

fn decode_pia_bytes(data: &[u8]) -> PlotResult<String> {
    if !data.starts_with(b"PIAFILEVERSION") {
        // Attempt direct UTF-8 / Latin-1 text parse or raw zlib fallback
        if let Some(pos) = find_zlib_header(data, 0) {
            if let Ok(s) = inflate_zlib(&data[pos..]) {
                return Ok(s);
            }
        }
        return Ok(String::from_utf8_lossy(data).into_owned());
    }

    if let Some(marker) = find_subslice(data, b"pmzlibcodec") {
        let search_from = marker + b"pmzlibcodec".len();
        // AutoCAD places a ~12..64 byte header after `pmzlibcodec` before the zlib stream (`0x78`).
        let mut cursor = search_from;
        while let Some(pos) = find_zlib_header(data, cursor) {
            if pos - search_from > 128 {
                break;
            }
            if let Ok(s) = inflate_zlib(&data[pos..]) {
                return Ok(s);
            }
            cursor = pos + 2;
        }
        return Err(PlotError::StyleParseError(
            "compressed PIA plot style missing valid zlib payload".to_string(),
        ));
    }

    Ok(String::from_utf8_lossy(data).into_owned())
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn find_zlib_header(data: &[u8], start: usize) -> Option<usize> {
    let mut i = start;
    while i + 1 < data.len() {
        if data[i] == 0x78 && matches!(data[i + 1], 0x01 | 0x5E | 0x9C | 0xDA) {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn inflate_zlib(slice: &[u8]) -> Result<String, std::io::Error> {
    let mut dec = ZlibDecoder::new(slice);
    let mut buf = Vec::new();
    dec.read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn parse_pia_text(text: &str) -> PlotResult<PlotStyleTable> {
    let mut is_stb = false;
    let mut description = String::new();
    let mut custom_lws = standard_ctb_lineweights();
    let mut styles: Vec<(usize, PlotStyleEntry)> = Vec::new();

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Root,
        CustomLwTable,
        PlotStyleList,
        PlotStyleItem(usize),
        AciTable,
        Other,
    }

    let mut stack: Vec<Section> = vec![Section::Root];
    let mut current_entry: Option<PlotStyleEntry> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }

        if line.ends_with('{') {
            let key = line.trim_end_matches('{').trim();
            let top = *stack.last().unwrap_or(&Section::Root);
            let next = match top {
                Section::Root => {
                    if key.eq_ignore_ascii_case("custom_lineweight_table") {
                        custom_lws.clear();
                        Section::CustomLwTable
                    } else if key.eq_ignore_ascii_case("plot_style") {
                        Section::PlotStyleList
                    } else if key.eq_ignore_ascii_case("aci_table") {
                        Section::AciTable
                    } else {
                        Section::Other
                    }
                }
                Section::PlotStyleList => {
                    if let Ok(idx) = key.parse::<usize>() {
                        current_entry = Some(PlotStyleEntry::default());
                        Section::PlotStyleItem(idx)
                    } else {
                        Section::Other
                    }
                }
                _ => Section::Other,
            };
            stack.push(next);
            continue;
        }

        if line == "}" {
            if let Some(Section::PlotStyleItem(idx)) = stack.pop() {
                if let Some(e) = current_entry.take() {
                    styles.push((idx, e));
                }
            }
            continue;
        }

        if let Some((k, v_raw)) = line.split_once('=') {
            let key = k.trim();
            let val = v_raw.trim().trim_matches('"');
            let top = *stack.last().unwrap_or(&Section::Root);
            match top {
                Section::Root => {
                    if key.eq_ignore_ascii_case("description") {
                        description = val.to_string();
                    } else if key.eq_ignore_ascii_case("aci_table_available") {
                        is_stb = val.eq_ignore_ascii_case("FALSE");
                    }
                }
                Section::CustomLwTable => {
                    if let (Ok(idx), Ok(mm)) = (key.parse::<usize>(), val.parse::<f64>()) {
                        if custom_lws.len() <= idx {
                            custom_lws.resize(idx + 1, 0.0);
                        }
                        custom_lws[idx] = mm;
                    }
                }
                Section::PlotStyleItem(_) => {
                    if let Some(e) = current_entry.as_mut() {
                        apply_pia_style_field(e, key, val, &custom_lws);
                    }
                }
                _ => {}
            }
        }
    }

    if styles.is_empty() && !text.contains("plot_style") {
        return Err(PlotError::StyleParseError(
            "no plot_style section found in table".to_string(),
        ));
    }

    let mut table = PlotStyleTable::empty(is_stb, description);
    table.custom_lineweights_mm = custom_lws;

    for (idx, entry) in styles {
        if !is_stb && idx < table.aci_table.len() {
            table.aci_table[idx] = entry.clone();
        }
        if !entry.name.is_empty() {
            table.named_styles.insert(entry.name.clone(), entry);
        }
    }

    Ok(table)
}

fn apply_pia_style_field(e: &mut PlotStyleEntry, key: &str, val: &str, custom_lws: &[f64]) {
    match key {
        "name" => e.name = val.to_string(),
        "color" => {
            if let Ok(c) = val.parse::<i64>() {
                if c != -1 {
                    let u = c as u32;
                    let high = (u >> 24) as u8;
                    if high == 0xC2 || high == 0 || (u & 0x00FF_FFFF) > 255 {
                        e.color = Some([
                            ((u >> 16) & 0xFF) as u8,
                            ((u >> 8) & 0xFF) as u8,
                            (u & 0xFF) as u8,
                        ]);
                    } else if (1..=255).contains(&(u & 0xFF)) {
                        e.color = Some(aci_to_rgb((u & 0xFF) as u8));
                    }
                }
            }
        }
        "color_policy" => {
            if let Ok(pol) = val.parse::<i32>() {
                if (pol & 2) != 0 {
                    e.grayscale = true;
                }
            }
        }
        "screening" => {
            if let Ok(s) = val.parse::<i32>() {
                e.screening = s.clamp(0, 100) as u8;
            }
        }
        "lineweight" => {
            if let Ok(idx) = val.parse::<usize>() {
                if idx == 0 {
                    e.lineweight_mm = None;
                } else if let Some(&mm) = custom_lws.get(idx) {
                    if mm > 0.0 {
                        e.lineweight_mm = Some(mm);
                    }
                }
            }
        }
        "end_cap_style" => {
            if let Ok(v) = val.parse::<i32>() {
                e.end_cap = match v {
                    0 => EndCapStyle::Butt,
                    1 => EndCapStyle::Square,
                    2 => EndCapStyle::Round,
                    3 => EndCapStyle::Diamond,
                    _ => EndCapStyle::UseObject,
                };
            }
        }
        "join_style" => {
            if let Ok(v) = val.parse::<i32>() {
                e.join_style = match v {
                    0 => JoinStyle::Miter,
                    1 => JoinStyle::Bevel,
                    2 => JoinStyle::Round,
                    3 => JoinStyle::Diamond,
                    _ => JoinStyle::UseObject,
                };
            }
        }
        "linetype" => {
            if let Ok(v) = val.parse::<i32>() {
                e.linetype_override = if (0..=30).contains(&v) {
                    Some(v as u8)
                } else {
                    None
                };
            }
        }
        "adaptive_linetype" => e.adaptive_linetype = val.eq_ignore_ascii_case("TRUE"),
        "fill_style" => {
            if let Ok(v) = val.parse::<u8>() {
                e.fill_style = v;
            }
        }
        _ => {}
    }
}
