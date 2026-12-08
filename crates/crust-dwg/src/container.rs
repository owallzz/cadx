//! Shared DWG container abstraction decoupling physical framing (`R13`–`R15`, `R2004+`, `R2007`)
//! from logical DWG section parsing (`Header`, `Classes`, `Handles`, `Objects`, etc.).

use crust_core::codepage::CodePage;
use crust_core::error::{CadError, Diagnostic, ReadOptions, Result};
use crust_core::version::CadVersion;
use indexmap::IndexMap;

/// Named raw DWG sections extracted from any version container.
#[derive(Debug, Clone)]
pub struct DwgContainer {
    pub version: CadVersion,
    pub maintenance_version: u8,
    pub codepage: CodePage,
    pub sections: IndexMap<String, Vec<u8>>,
    pub diagnostics: Vec<Diagnostic>,
}

impl DwgContainer {
    pub fn new(version: CadVersion, codepage: CodePage) -> Self {
        Self {
            version,
            maintenance_version: version.default_maintenance_version(),
            codepage,
            sections: IndexMap::new(),
            diagnostics: Vec::new(),
        }
    }

    pub fn section(&self, name: &str) -> Option<&[u8]> {
        self.sections.get(name).map(|v| v.as_slice())
    }
}

/// Inspects the first 6 bytes of a DWG file buffer to detect [`CadVersion`].
pub fn detect_dwg_version(data: &[u8]) -> Result<CadVersion> {
    if data.len() < 6 {
        return Err(CadError::InvalidFormat("file too short to be DWG".to_string()));
    }
    let tag = std::str::from_utf8(&data[0..6])
        .map_err(|_| CadError::InvalidFormat("non-ASCII DWG magic header".to_string()))?;
    let ver = CadVersion::from_code(tag)
        .ok_or_else(|| CadError::UnsupportedVersion(tag.to_string()))?;
    if !ver.supports_dwg() {
        return Err(CadError::UnsupportedVersion(format!(
            "{tag} is only supported in DXF format"
        )));
    }
    Ok(ver)
}

/// Unpacks any supported DWG (`R13`–`R2018`) file into logical sections.
pub fn unpack_dwg(data: &[u8], opts: &ReadOptions) -> Result<DwgContainer> {
    if data.len() > opts.max_file_size {
        return Err(CadError::LimitExceeded(format!(
            "DWG file size {} exceeds limit {}",
            data.len(),
            opts.max_file_size
        )));
    }
    let version = detect_dwg_version(data)?;
    match version {
        CadVersion::R13 | CadVersion::R14 | CadVersion::R2000 => {
            crate::container_r13_r15::unpack(data, version, opts)
        }
        CadVersion::R2007 => crate::container_r2007::unpack(data, version, opts),
        CadVersion::R2004 | CadVersion::R2010 | CadVersion::R2013 | CadVersion::R2018 => {
            crate::container_r2004::unpack(data, version, opts)
        }
        CadVersion::R12 => Err(CadError::UnsupportedVersion("R12 has no DWG binary".to_string())),
    }
}

/// Packs logical DWG sections into a binary `.dwg` file for `container.version`.
pub fn pack_dwg(container: &DwgContainer, password: Option<&str>) -> Result<Vec<u8>> {
    match container.version {
        CadVersion::R13 | CadVersion::R14 | CadVersion::R2000 => {
            crate::container_r13_r15::pack(container)
        }
        CadVersion::R2007 => crate::container_r2007::pack(container, password),
        CadVersion::R2004 | CadVersion::R2010 | CadVersion::R2013 | CadVersion::R2018 => {
            crate::container_r2004::pack(container, password)
        }
        CadVersion::R12 => Err(CadError::UnsupportedVersion("R12 DWG write unsupported".to_string())),
    }
}
