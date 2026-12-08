//! Visual style primitives: ACI / TrueColor palette, lineweights, and transparency.

use serde::{Deserialize, Serialize};

/// AutoCAD standard color representation supporting ByLayer, ByBlock,
/// indexed ACI (`1..=255`), 24-bit TrueColor, and named color books.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Color {
    /// Inherit color from the entity's layer (DXF group 62 = 256).
    #[default]
    ByLayer,
    /// Inherit color from the enclosing block reference (DXF group 62 = 0).
    ByBlock,
    /// AutoCAD Color Index (`1..=255`).
    Index(u8),
    /// 24-bit TrueColor RGB (R2004+, DXF group 420).
    TrueColor { r: u8, g: u8, b: u8 },
    /// Named color book entry (R2004+, DXF group 430 `"Book$Color"` + 420 RGB).
    ColorBook {
        book_name: String,
        color_name: String,
        r: u8,
        g: u8,
        b: u8,
    },
    /// No explicit color / foreground sentinel (DWG method `0xC8`).
    None,
}

impl Color {
    pub const RED: Self = Self::Index(1);
    pub const YELLOW: Self = Self::Index(2);
    pub const GREEN: Self = Self::Index(3);
    pub const CYAN: Self = Self::Index(4);
    pub const BLUE: Self = Self::Index(5);
    pub const MAGENTA: Self = Self::Index(6);
    pub const WHITE: Self = Self::Index(7);
    pub const DARK_GRAY: Self = Self::Index(8);
    pub const LIGHT_GRAY: Self = Self::Index(9);

    /// Creates a 24-bit TrueColor value.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::TrueColor { r, g, b }
    }

    /// Creates an indexed ACI color, normalizing `0` to `ByBlock` and handling `1..=255`.
    pub const fn from_aci(index: u8) -> Self {
        if index == 0 {
            Self::ByBlock
        } else {
            Self::Index(index)
        }
    }

    /// Creates a color from a DXF group 62 signed integer (`0` = ByBlock, `256` = ByLayer).
    /// Negative ACI values denote a turned-off layer in `LAYER` records; use `abs()` for color.
    pub const fn from_dxf_aci(code62: i16) -> Self {
        let abs = code62.unsigned_abs();
        match abs {
            0 => Self::ByBlock,
            256 => Self::ByLayer,
            1..=255 => Self::Index(abs as u8),
            _ => Self::ByLayer,
        }
    }

    /// Returns the DXF group 62 integer representation (`0`..=`256`).
    pub fn to_dxf_aci(&self) -> i16 {
        match self {
            Self::ByLayer | Self::None => 256,
            Self::ByBlock => 0,
            Self::Index(i) => *i as i16,
            Self::TrueColor { r, g, b }
            | Self::ColorBook { r, g, b, .. } => nearest_aci(*r, *g, *b) as i16,
        }
    }

    /// Parses a DXF group 420 24-bit TrueColor integer.
    pub const fn from_dxf_truecolor(code420: i32) -> Self {
        let u = code420 as u32;
        Self::TrueColor {
            r: ((u >> 16) & 0xFF) as u8,
            g: ((u >> 8) & 0xFF) as u8,
            b: (u & 0xFF) as u8,
        }
    }

    /// Encodes TrueColor or ColorBook as DXF group 420 (`None` for ACI/ByLayer/ByBlock).
    pub const fn to_dxf_truecolor(&self) -> Option<i32> {
        match *self {
            Self::TrueColor { r, g, b }
            | Self::ColorBook { r, g, b, .. } => {
                Some((((r as u32) << 16) | ((g as u32) << 8) | (b as u32)) as i32)
            }
            _ => None,
        }
    }

    /// Decodes a DWG R2004+ `CMC` field (`index`, `rgb_raw`, optional `"book$name"`).
    ///
    /// In DWG `CMC`:
    /// - High byte `0xC0`: ByLayer
    /// - High byte `0xC1`: ByBlock
    /// - High byte `0xC2`: TrueColor RGB in low 24 bits (or ColorBook if `book_name` present)
    /// - High byte `0xC3`: Indexed ACI in low 8 bits (or `index`)
    /// - High byte `0xC8`: None / Foreground
    pub fn from_dwg_cmc(index: u16, rgb_raw: u32, book_and_name: Option<String>) -> Self {
        let method = (rgb_raw >> 24) as u8;
        let r = ((rgb_raw >> 16) & 0xFF) as u8;
        let g = ((rgb_raw >> 8) & 0xFF) as u8;
        let b = (rgb_raw & 0xFF) as u8;
        if let Some(combined) = book_and_name.filter(|s| !s.is_empty()) {
            let (book_name, color_name) = match combined.split_once('$') {
                Some((bk, nm)) => (bk.to_string(), nm.to_string()),
                None => (String::new(), combined),
            };
            return Self::ColorBook {
                book_name,
                color_name,
                r,
                g,
                b,
            };
        }
        match method {
            0xC0 => Self::ByLayer,
            0xC1 => Self::ByBlock,
            0xC2 => Self::TrueColor { r, g, b },
            0xC3 => Self::from_dxf_aci((rgb_raw & 0xFF) as i16),
            0xC8 => Self::None,
            _ => Self::from_dxf_aci(index as i16),
        }
    }

    /// Encodes into DWG R2004+ `CMC` `(index, rgb_with_method, optional_book_dollar_name)`.
    pub fn to_dwg_cmc(&self) -> (u16, u32, Option<String>) {
        match self {
            Self::ByLayer => (256, 0xC000_0000, None),
            Self::ByBlock => (0, 0xC100_0000, None),
            Self::None => (257, 0xC800_0000, None),
            Self::Index(i) => (*i as u16, 0xC300_0000 | (*i as u32), None),
            Self::TrueColor { r, g, b } => {
                let aci = nearest_aci(*r, *g, *b) as u16;
                let rgb = 0xC200_0000 | ((*r as u32) << 16) | ((*g as u32) << 8) | (*b as u32);
                (aci, rgb, None)
            }
            Self::ColorBook {
                book_name,
                color_name,
                r,
                g,
                b,
            } => {
                let aci = nearest_aci(*r, *g, *b) as u16;
                let rgb = 0xC200_0000 | ((*r as u32) << 16) | ((*g as u32) << 8) | (*b as u32);
                let combined = if book_name.is_empty() {
                    color_name.clone()
                } else {
                    format!("{book_name}${color_name}")
                };
                (aci, rgb, Some(combined))
            }
        }
    }

    /// Resolves to concrete `[r, g, b]` using fallback `layer_color` and `block_color`.
    pub fn resolve_rgb(&self, layer_color: Option<&Color>, block_color: Option<&Color>) -> [u8; 3] {
        match self {
            Self::ByLayer => layer_color
                .filter(|c| !matches!(c, Self::ByLayer))
                .map(|c| c.resolve_rgb(None, block_color))
                .unwrap_or([255, 255, 255]),
            Self::ByBlock => block_color
                .filter(|c| !matches!(c, Self::ByBlock))
                .map(|c| c.resolve_rgb(layer_color, None))
                .unwrap_or([255, 255, 255]),
            Self::Index(i) => aci_to_rgb(*i),
            Self::TrueColor { r, g, b }
            | Self::ColorBook { r, g, b, .. } => [*r, *g, *b],
            Self::None => [255, 255, 255],
        }
    }

    /// Formats as a CSS hex color string (e.g. `"#ff0000"`).
    pub fn to_hex_css(&self, layer_color: Option<&Color>, block_color: Option<&Color>) -> String {
        let [r, g, b] = self.resolve_rgb(layer_color, block_color);
        format!("#{r:02x}{g:02x}{b:02x}")
    }
}

/// Maps an AutoCAD Color Index (`0..=255`) to its `[r, g, b]` triple using the
/// standard 256-color palette.
pub const fn aci_to_rgb(index: u8) -> [u8; 3] {
    match index {
        0 => [0, 0, 0],
        1 => [255, 0, 0],
        2 => [255, 255, 0],
        3 => [0, 255, 0],
        4 => [0, 255, 255],
        5 => [0, 0, 255],
        6 => [255, 0, 255],
        7 => [255, 255, 255],
        8 => [65, 65, 65],
        9 => [128, 128, 128],
        250 => [51, 51, 51],
        251 => [91, 91, 91],
        252 => [132, 132, 132],
        253 => [173, 173, 173],
        254 => [214, 214, 214],
        255 => [255, 255, 255],
        10..=249 => aci_wheel_rgb(index),
    }
}

const fn aci_wheel_rgb(index: u8) -> [u8; 3] {
    let offset = (index - 10) as u32;
    let hue = offset / 10; // 0..23
    let variant = offset % 10; // 0..9
    let level = (variant / 2) as usize; // 0..4
    let is_pastel = (variant % 2) == 1;

    const HIGH_VALS: [u32; 5] = [255, 204, 153, 102, 76];
    let hi = HIGH_VALS[level];
    let lo = if is_pastel { hi / 2 } else { 0 };

    let sector = hue / 4; // 0..5
    let frac = hue % 4; // 0..3
    let rising = lo + ((hi - lo) * frac) / 4;
    let falling = lo + ((hi - lo) * (4 - frac)) / 4;

    let (r, g, b) = match sector {
        0 => (hi, rising, lo),
        1 => (falling, hi, lo),
        2 => (lo, hi, rising),
        3 => (lo, falling, hi),
        4 => (rising, lo, hi),
        _ => (hi, lo, falling),
    };
    [r as u8, g as u8, b as u8]
}

/// Finds the closest standard ACI index (`1..=255`) by squared Euclidean RGB distance.
pub fn nearest_aci(r: u8, g: u8, b: u8) -> u8 {
    let mut best_idx = 7u8;
    let mut best_dist = u32::MAX;
    let mut i = 1u8;
    loop {
        let [pr, pg, pb] = aci_to_rgb(i);
        let dr = (r as i32) - (pr as i32);
        let dg = (g as i32) - (pg as i32);
        let db = (b as i32) - (pb as i32);
        let dist = (dr * dr + dg * dg + db * db) as u32;
        if dist < best_dist {
            best_dist = dist;
            best_idx = i;
            if dist == 0 {
                return best_idx;
            }
        }
        if i == 255 {
            break;
        }
        i += 1;
    }
    best_idx
}

/// Standard 24 discrete AutoCAD lineweights in hundredths of a millimeter (`DWG` indices `0..=23`).
pub const DWG_LINEWEIGHT_TABLE: [i16; 24] = [
    0, 5, 9, 13, 15, 18, 20, 25, 30, 35, 40, 50, 53, 60, 70, 80, 90, 100, 106, 120, 140, 158, 200,
    211,
];

/// AutoCAD entity or layer lineweight specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum LineWeight {
    /// Inherit from entity's layer (DXF group 370 = `-1`, DWG index = `29`).
    #[default]
    ByLayer,
    /// Inherit from enclosing block reference (DXF group 370 = `-2`, DWG index = `30`).
    ByBlock,
    /// Drawing default (`$LWDEFAULT`, DXF group 370 = `-3`, DWG index = `31`).
    Default,
    /// Explicit thickness in hundredths of a millimeter (e.g. `25` = `0.25 mm`).
    Millimeters(i16),
}

impl LineWeight {
    /// Converts from a DXF group 370 signed integer.
    pub const fn from_dxf_i16(val: i16) -> Self {
        match val {
            -1 => Self::ByLayer,
            -2 => Self::ByBlock,
            -3 => Self::Default,
            n if n >= 0 => Self::Millimeters(n),
            _ => Self::Default,
        }
    }

    /// Converts to a DXF group 370 signed integer.
    pub const fn to_dxf_i16(self) -> i16 {
        match self {
            Self::ByLayer => -1,
            Self::ByBlock => -2,
            Self::Default => -3,
            Self::Millimeters(v) => v,
        }
    }

    /// Converts from a DWG 5-bit lineweight index (`0..=31`).
    pub const fn from_dwg_index(idx: u8) -> Self {
        match idx {
            0..=23 => Self::Millimeters(DWG_LINEWEIGHT_TABLE[idx as usize]),
            29 => Self::ByLayer,
            30 => Self::ByBlock,
            _ => Self::Default,
        }
    }

    /// Converts to a DWG 5-bit lineweight index (`0..=31`), snapping explicit
    /// thicknesses to the nearest supported table entry.
    pub fn to_dwg_index(self) -> u8 {
        match self {
            Self::ByLayer => 29,
            Self::ByBlock => 30,
            Self::Default => 31,
            Self::Millimeters(v) => {
                let mut best_i = 0u8;
                let mut best_diff = i32::MAX;
                for (i, &w) in DWG_LINEWEIGHT_TABLE.iter().enumerate() {
                    let diff = ((v as i32) - (w as i32)).abs();
                    if diff < best_diff {
                        best_diff = diff;
                        best_i = i as u8;
                    }
                }
                best_i
            }
        }
    }

    /// Returns thickness in millimeters if explicit, or fallback in mm (`0.25` for default).
    pub const fn to_mm(self) -> Option<f64> {
        match self {
            Self::Millimeters(v) => Some((v as f64) / 100.0),
            Self::Default => Some(0.25),
            Self::ByLayer | Self::ByBlock => None,
        }
    }
}

/// AutoCAD entity or layer transparency (`R2004+`, DXF group 440).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Transparency {
    #[default]
    ByLayer,
    ByBlock,
    /// Explicit opacity alpha: `0` = fully transparent (100% transparency), `255` = opaque.
    Alpha(u8),
}

impl Transparency {
    /// Creates transparency from percentage `0` (opaque) .. `90` (90% transparent).
    pub fn from_percent(percent: u8) -> Self {
        let clamped = percent.min(100) as f64;
        let alpha = ((1.0 - clamped / 100.0) * 255.0).round() as u8;
        Self::Alpha(alpha)
    }

    /// Decodes a DXF group 440 signed 32-bit integer or DWG entity transparency bitfield.
    pub const fn from_dxf_i32(val: i32) -> Self {
        let u = val as u32;
        match u >> 24 {
            0x01 => Self::ByBlock,
            0x02 => Self::Alpha((u & 0xFF) as u8),
            _ => Self::ByLayer,
        }
    }

    /// Encodes to a DXF group 440 signed 32-bit integer (`None` if `ByLayer`).
    pub const fn to_dxf_i32(self) -> Option<i32> {
        match self {
            Self::ByLayer => None,
            Self::ByBlock => Some(0x0100_0000u32 as i32),
            Self::Alpha(a) => Some((0x0200_0000u32 | (a as u32)) as i32),
        }
    }

    /// Decodes a DWG transparency `RL`/`BL` value.
    pub const fn from_dwg_u32(val: u32) -> Self {
        Self::from_dxf_i32(val as i32)
    }

    /// Encodes to a DWG transparency `BL` value.
    pub const fn to_dwg_u32(self) -> u32 {
        match self {
            Self::ByLayer => 0x0300_0000,
            Self::ByBlock => 0x0100_0000,
            Self::Alpha(a) => 0x0200_0000 | (a as u32),
        }
    }

    /// Returns opacity in `0.0..=1.0` (`1.0` = opaque), or `None` if inherited.
    pub const fn opacity(self) -> Option<f64> {
        match self {
            Self::Alpha(a) => Some((a as f64) / 255.0),
            Self::ByLayer | Self::ByBlock => None,
        }
    }
}

/// Plot style assignment mode stored in DWG entity flags and `LAYER` plotstyle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum PlotStyleMode {
    #[default]
    ByLayer = 0,
    ByBlock = 1,
    DictionaryDefault = 2,
    ByObjectId = 3,
}

impl PlotStyleMode {
    pub const fn from_u8(val: u8) -> Self {
        match val & 0x03 {
            0 => Self::ByLayer,
            1 => Self::ByBlock,
            2 => Self::DictionaryDefault,
            _ => Self::ByObjectId,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aci_primaries_and_wheel_match_spec() {
        assert_eq!(aci_to_rgb(1), [255, 0, 0]);
        assert_eq!(aci_to_rgb(2), [255, 255, 0]);
        assert_eq!(aci_to_rgb(3), [0, 255, 0]);
        assert_eq!(aci_to_rgb(4), [0, 255, 255]);
        assert_eq!(aci_to_rgb(5), [0, 0, 255]);
        assert_eq!(aci_to_rgb(6), [255, 0, 255]);
        assert_eq!(aci_to_rgb(7), [255, 255, 255]);
        assert_eq!(aci_to_rgb(30), [255, 127, 0]);
        assert_eq!(aci_to_rgb(31), [255, 191, 127]);
        assert_eq!(aci_to_rgb(250), [51, 51, 51]);
        assert_eq!(aci_to_rgb(255), [255, 255, 255]);
        assert_eq!(nearest_aci(254, 1, 1), 1);
    }

    #[test]
    fn lineweight_dwg_roundtrip() {
        for (idx, &mm) in DWG_LINEWEIGHT_TABLE.iter().enumerate() {
            let lw = LineWeight::from_dwg_index(idx as u8);
            assert_eq!(lw, LineWeight::Millimeters(mm));
            assert_eq!(lw.to_dwg_index(), idx as u8);
        }
        assert_eq!(LineWeight::from_dwg_index(29), LineWeight::ByLayer);
        assert_eq!(LineWeight::from_dwg_index(30), LineWeight::ByBlock);
        assert_eq!(LineWeight::from_dwg_index(31), LineWeight::Default);
    }

    #[test]
    fn color_cmc_and_transparency_roundtrip() {
        let tc = Color::rgb(12, 34, 56);
        let (idx, raw, book) = tc.to_dwg_cmc();
        assert!(book.is_none());
        assert_eq!(Color::from_dwg_cmc(idx, raw, None), tc);

        let t = Transparency::Alpha(128);
        let encoded = t.to_dxf_i32().unwrap();
        assert_eq!(Transparency::from_dxf_i32(encoded), t);
    }
}
