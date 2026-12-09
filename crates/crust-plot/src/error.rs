//! Error types for the CAD plotting engine.

use thiserror::Error;

/// Result alias for plotting operations.
pub type PlotResult<T> = std::result::Result<T, PlotError>;

/// Errors produced while preparing or rendering a plot.
#[derive(Debug, Error)]
pub enum PlotError {
    /// Invalid paper, scale, margin, color, or window option.
    #[error("invalid plot option: {0}")]
    InvalidOptions(String),

    /// Requested layout name was not found in the document.
    #[error("layout not found: '{0}'")]
    LayoutNotFound(String),

    /// Malformed or unsupported `.ctb`/`.stb` plot style table.
    #[error("failed to parse plot style table: {0}")]
    StyleParseError(String),

    /// Rasterizer or output encoder failure.
    #[error("plot render error: {0}")]
    RenderError(String),

    /// File I/O failure.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
