//! CAD file format versions supported by `crust`.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Major AutoCAD DWG/DXF format versions.
///
/// Ordered chronologically from oldest (`R12`) to newest (`R2018`, which covers
/// AutoCAD 2018 through AutoCAD 2026 under the `AC1032` format code).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
pub enum CadVersion {
    /// AutoCAD Release 11 / 12 (`AC1009`) — DXF only.
    R12,
    /// AutoCAD Release 13 (`AC1012`).
    R13,
    /// AutoCAD Release 14 (`AC1014`).
    R14,
    /// AutoCAD 2000 / 2000i / 2002 (`AC1015`).
    R2000,
    /// AutoCAD 2004 / 2005 / 2006 (`AC1018`).
    R2004,
    /// AutoCAD 2007 / 2008 / 2009 (`AC1021`).
    R2007,
    /// AutoCAD 2010 / 2011 / 2012 (`AC1024`).
    R2010,
    /// AutoCAD 2013 / 2014 / 2015 / 2016 / 2017 (`AC1027`).
    R2013,
    /// AutoCAD 2018 – 2026 (`AC1032`).
    #[default]
    R2018,
}

impl CadVersion {
    /// All supported versions in chronological order.
    pub const ALL: &'static [CadVersion] = &[
        Self::R12,
        Self::R13,
        Self::R14,
        Self::R2000,
        Self::R2004,
        Self::R2007,
        Self::R2010,
        Self::R2013,
        Self::R2018,
    ];

    /// All versions supported by the DWG binary codec.
    pub const ALL_DWG: &'static [CadVersion] = &[
        Self::R13,
        Self::R14,
        Self::R2000,
        Self::R2004,
        Self::R2007,
        Self::R2010,
        Self::R2013,
        Self::R2018,
    ];

    /// Returns the 6-character AutoCAD version identifier string (e.g. `"AC1032"`).
    pub const fn as_code(self) -> &'static str {
        match self {
            Self::R12 => "AC1009",
            Self::R13 => "AC1012",
            Self::R14 => "AC1014",
            Self::R2000 => "AC1015",
            Self::R2004 => "AC1018",
            Self::R2007 => "AC1021",
            Self::R2010 => "AC1024",
            Self::R2013 => "AC1027",
            Self::R2018 => "AC1032",
        }
    }

    /// Parses an AutoCAD version string (`"AC1032"`, `"R2018"`, `"2018"`, etc.).
    pub fn from_code(s: &str) -> Option<Self> {
        let trimmed = s.trim();
        match trimmed.to_ascii_uppercase().as_str() {
            "AC1009" | "R11" | "R12" | "12" => Some(Self::R12),
            "AC1012" | "R13" | "13" => Some(Self::R13),
            "AC1014" | "R14" | "14" => Some(Self::R14),
            "AC1015" | "R2000" | "2000" | "R15" => Some(Self::R2000),
            "AC1018" | "R2004" | "2004" | "R18" => Some(Self::R2004),
            "AC1021" | "R2007" | "2007" | "R21" => Some(Self::R2007),
            "AC1024" | "R2010" | "2010" | "R24" => Some(Self::R2010),
            "AC1027" | "R2013" | "2013" | "R27" => Some(Self::R2013),
            "AC1032" | "R2018" | "2018" | "R2024" | "R2025" | "R2026" | "R32" => Some(Self::R2018),
            _ => None,
        }
    }

    /// Numeric version code stored in `AcDb:AuxHeader`.
    pub const fn aux_header_version(self) -> u16 {
        match self {
            Self::R12 => 18,
            Self::R13 => 19,
            Self::R14 => 21,
            Self::R2000 => 23,
            Self::R2004 => 25,
            Self::R2007 => 27,
            Self::R2010 => 29,
            Self::R2013 => 31,
            Self::R2018 => 33,
        }
    }

    /// Maps an `AcDb:AuxHeader` numeric version back to [`CadVersion`].
    pub const fn from_aux_header_version(v: u16) -> Option<Self> {
        match v {
            17 | 18 => Some(Self::R12),
            19 | 20 => Some(Self::R13),
            21 => Some(Self::R14),
            22 | 23 => Some(Self::R2000),
            24 | 25 => Some(Self::R2004),
            26 | 27 => Some(Self::R2007),
            28 | 29 => Some(Self::R2010),
            30 | 31 => Some(Self::R2013),
            32 | 33 => Some(Self::R2018),
            _ => None,
        }
    }

    /// Default AutoCAD maintenance release version for writing DWG headers.
    pub const fn default_maintenance_version(self) -> u8 {
        match self {
            Self::R12 | Self::R13 | Self::R14 | Self::R2000 | Self::R2004 | Self::R2007 => 0,
            Self::R2010 => 0,
            Self::R2013 => 8,
            Self::R2018 => 4,
        }
    }

    /// Whether this version supports binary DWG encoding/decoding in `crust-dwg`.
    pub const fn supports_dwg(self) -> bool {
        !matches!(self, Self::R12)
    }

    /// Whether DXF text strings in this version use native UTF-8 instead of ANSI codepages.
    pub const fn uses_utf8_dxf(self) -> bool {
        matches!(
            self,
            Self::R2007 | Self::R2010 | Self::R2013 | Self::R2018
        )
    }

    /// Whether DWG files in this version separate Unicode strings into an object string stream.
    pub const fn uses_string_stream_dwg(self) -> bool {
        matches!(
            self,
            Self::R2007 | Self::R2010 | Self::R2013 | Self::R2018
        )
    }

    /// Whether DWG files in this version use the R2010+ handle-stream bit size and compressed `OT`.
    pub const fn is_r2010_or_later(self) -> bool {
        matches!(self, Self::R2010 | Self::R2013 | Self::R2018)
    }

    /// Whether DWG/DXF uses the R2004+ TrueColor (`CMC`/`ENC`) and section-page architecture.
    pub const fn is_r2004_or_later(self) -> bool {
        !matches!(self, Self::R12 | Self::R13 | Self::R14 | Self::R2000)
    }

    /// Whether DXF files require handles, `CLASSES`, `OBJECTS`, and `AcDb*` subclass markers.
    pub const fn requires_dxf_r13_structure(self) -> bool {
        !matches!(self, Self::R12)
    }

    /// Human-readable release name.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::R12 => "R12 (AC1009)",
            Self::R13 => "R13 (AC1012)",
            Self::R14 => "R14 (AC1014)",
            Self::R2000 => "R2000 (AC1015)",
            Self::R2004 => "R2004 (AC1018)",
            Self::R2007 => "R2007 (AC1021)",
            Self::R2010 => "R2010 (AC1024)",
            Self::R2013 => "R2013 (AC1027)",
            Self::R2018 => "R2018 (AC1032)",
        }
    }
}

impl fmt::Display for CadVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_code())
    }
}

impl std::str::FromStr for CadVersion {
    type Err = crate::CadError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_code(s).ok_or_else(|| crate::CadError::UnsupportedVersion(s.to_string()))
    }
}
