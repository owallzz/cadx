//! Core CAD data model, math, styles, tessellation, and vector exporters for DWG and DXF.

pub mod classes;
pub mod codepage;
pub mod document;
pub mod entities;
pub mod error;
pub mod export;
pub mod handle;
pub mod header;
pub mod math;
pub mod objects;
pub mod style;
pub mod tables;
pub mod tessellate;
pub mod version;
pub mod xdata;

pub use document::{AuditReport, Document, PurgeReport, SpaceMut, SpaceRef};
pub use error::{CadError, Diagnostic, ReadMode, ReadOptions, ReadResult, Result, Severity};
pub use handle::{Handle, HandleAllocator, HandleRef, HandleRefKind};
pub use math::{BoundingBox2, BoundingBox3, Mat4, Ocs, Point2, Point3, Vec2, Vec3};
pub use style::{Color, LineWeight, PlotStyleMode, Transparency};
pub use version::CadVersion;

/// Common types and builders for ergonomic imports (`use crust_core::prelude::*;`).
pub mod prelude {
    pub use crate::codepage::CodePage;
    pub use crate::document::{AuditReport, Document, PurgeReport, SpaceMut, SpaceRef};
    pub use crate::entities::*;
    pub use crate::error::{CadError, Diagnostic, ReadMode, ReadOptions, ReadResult, Result, Severity};
    pub use crate::export::{to_geojson, to_svg, SvgOptions};
    pub use crate::handle::{Handle, HandleRef, HandleRefKind};
    pub use crate::header::{DimVars, Header, JulianDateTime, PreviewImage, SummaryInfo};
    pub use crate::math::{BoundingBox2, BoundingBox3, Mat4, Ocs, Point2, Point3, Vec2, Vec3};
    pub use crate::objects::{CadObject, CadObjectKind, DxfValue, GroupPair};
    pub use crate::style::{aci_to_rgb, nearest_aci, Color, LineWeight, PlotStyleMode, Transparency};
    pub use crate::tables::*;
    pub use crate::tessellate::{
        tessellate_document, TessellatedMesh, TessellatedPath, TessellatedScene, TessellationOptions,
    };
    pub use crate::version::CadVersion;
    pub use crate::xdata::{AcisEntityData, AcisFormat, ExtendedData, ProxyGraphics, XDataItem};
}
