//! Error, diagnostic, and read/write option types.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Unified error type across all `crust` crates.
#[derive(Debug, Error)]
pub enum CadError {
    /// Underlying I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Unsupported AutoCAD version code or format feature.
    #[error("unsupported CAD version: {0}")]
    UnsupportedVersion(String),

    /// Input does not match a valid DWG or DXF file.
    #[error("invalid file format: {0}")]
    InvalidFormat(String),

    /// Structural or semantic corruption encountered in strict mode.
    #[error("corrupt CAD data: {0}")]
    CorruptData(String),

    /// CRC or section checksum validation failed.
    #[error("CRC/checksum mismatch in {context}: expected {expected:#x}, got {actual:#x}")]
    CrcMismatch {
        context: String,
        expected: u64,
        actual: u64,
    },

    /// LZ77 decompression failure.
    #[error("decompression error: {0}")]
    DecompressionError(String),

    /// Reed-Solomon error correction could not recover block.
    #[error("Reed-Solomon decode error: {0}")]
    ReedSolomonError(String),

    /// Encryption / decryption error.
    #[error("encryption error: {0}")]
    EncryptionError(String),

    /// Missing or incorrect password for an encrypted drawing.
    #[error("invalid or missing password for encrypted drawing")]
    InvalidPassword,

    /// Referenced handle does not exist in the database.
    #[error("missing handle: {0}")]
    MissingHandle(String),

    /// Invalid geometric operation or degenerate curve/mesh.
    #[error("invalid geometry: {0}")]
    InvalidGeometry(String),

    /// Character encoding or codepage conversion failure.
    #[error("encoding error: {0}")]
    EncodingError(String),

    /// Input exceeded configured safety limit (prevents OOM on hostile files).
    #[error("safety limit exceeded: {0}")]
    LimitExceeded(String),
}

/// Convenience result alias.
pub type Result<T> = std::result::Result<T, CadError>;

/// Severity level for non-fatal diagnostics collected during reading or auditing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// Non-fatal diagnostic message emitted while reading or auditing a drawing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: String,
    pub message: String,
    pub location: Option<String>,
}

impl Diagnostic {
    /// Creates a new warning diagnostic.
    pub fn warning(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            code: code.into(),
            message: message.into(),
            location: None,
        }
    }

    /// Creates a new error diagnostic (used in lenient mode).
    pub fn error(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            code: code.into(),
            message: message.into(),
            location: None,
        }
    }

    /// Creates an informational diagnostic.
    pub fn info(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Info,
            code: code.into(),
            message: message.into(),
            location: None,
        }
    }

    /// Attaches a location context string.
    pub fn with_location(mut self, loc: impl Into<String>) -> Self {
        self.location = Some(loc.into());
        self
    }
}

/// Controls how readers handle recoverable specification deviations or bad CRCs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ReadMode {
    /// Fail immediately on any CRC mismatch, trailing structural error, or unknown framing error.
    Strict,
    /// Recover whenever possible, emitting [`Diagnostic`] entries for anomalies.
    #[default]
    Lenient,
}

/// Configuration options for reading DWG or DXF inputs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadOptions {
    /// Strict vs. lenient recovery mode.
    pub mode: ReadMode,
    /// Password for encrypted R2004+ DWG files.
    pub password: Option<String>,
    /// Maximum allowed file size in bytes (default: 512 MiB).
    pub max_file_size: usize,
    /// Maximum allowed object count (default: 5_000_000).
    pub max_objects: usize,
    /// Maximum allowed collection/array/vertex count per entity (default: 10_000_000).
    pub max_elements: usize,
}

impl Default for ReadOptions {
    fn default() -> Self {
        Self {
            mode: ReadMode::Lenient,
            password: None,
            max_file_size: 512 * 1024 * 1024,
            max_objects: 5_000_000,
            max_elements: 10_000_000,
        }
    }
}

impl ReadOptions {
    /// Returns strict reading options.
    pub fn strict() -> Self {
        Self {
            mode: ReadMode::Strict,
            ..Default::default()
        }
    }

    /// Returns lenient reading options.
    pub fn lenient() -> Self {
        Self::default()
    }

    /// Attaches a password for encrypted DWG drawings.
    pub fn with_password(mut self, password: impl Into<String>) -> Self {
        self.password = Some(password.into());
        self
    }
}

/// Output of reading a CAD file, pairing the parsed [`crate::Document`] with any diagnostics.
#[derive(Debug, Clone)]
pub struct ReadResult {
    pub document: crate::Document,
    pub diagnostics: Vec<Diagnostic>,
}
