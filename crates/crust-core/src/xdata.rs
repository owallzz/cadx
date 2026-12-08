//! Extended Entity Data (XDATA/EED), proxy graphics, and ACIS SAT/SAB storage.

use crate::handle::Handle;
use crate::math::Point3;
use serde::{Deserialize, Serialize};
use indexmap::IndexMap;

/// Extended Entity Data (XDATA in DXF, EED in DWG) grouped by registered application name.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ExtendedData {
    pub apps: IndexMap<String, Vec<XDataItem>>,
}

impl ExtendedData {
    pub fn is_empty(&self) -> bool {
        self.apps.is_empty()
    }

    pub fn push(&mut self, app_name: impl Into<String>, item: XDataItem) {
        self.apps.entry(app_name.into()).or_default().push(item);
    }
}

/// A typed XDATA / EED entry corresponding to DXF group codes `1000..=1071`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum XDataItem {
    /// Group 1000: ASCII/Unicode string (up to 255 bytes in legacy DXF).
    String(String),
    /// Group 1002: `{` (`open = true`) or `}` (`open = false`) control brace.
    ControlBrace { open: bool },
    /// Group 1003: Layer name (resolved from layer handle in DWG).
    LayerName(String),
    /// Group 1004: Raw binary chunk (up to 127 bytes).
    BinaryChunk(Vec<u8>),
    /// Group 1005: Database object handle reference.
    Handle(Handle),
    /// Group 1010: 3D point (not transformed on move/rotate).
    Point3D(Point3),
    /// Group 1011: 3D world-space position.
    WorldSpacePosition(Point3),
    /// Group 1012: 3D world-space displacement.
    WorldSpaceDisplacement(Point3),
    /// Group 1013: 3D world-space direction.
    WorldDirection(Point3),
    /// Group 1040: Real floating-point value.
    Real(f64),
    /// Group 1041: Distance value (scales with entity).
    Distance(f64),
    /// Group 1042: Scale factor value.
    ScaleFactor(f64),
    /// Group 1070: 16-bit signed integer.
    Int16(i16),
    /// Group 1071: 32-bit signed integer.
    Int32(i32),
}

/// Preserved DWG proxy graphics blob (plus optional parsed primitives).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ProxyGraphics {
    /// Raw proxy graphics byte payload for lossless DWG round-trips.
    pub raw_bytes: Vec<u8>,
    /// Decoded graphics chunks (populated when parsing proxy entities/graphics).
    pub chunks: Vec<ProxyGraphicChunk>,
}

/// Decoded proxy entity graphic chunk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ProxyGraphicChunk {
    Extents { min: Point3, max: Point3 },
    Circle { center: Point3, radius: f64, normal: Point3 },
    Polyline { points: Vec<Point3> },
    Polygon { points: Vec<Point3> },
    SubentColor(u32),
    SubentTrueColor { r: u8, g: u8, b: u8 },
    SubentLayer(u32),
    Unknown { chunk_type: u32, data: Vec<u8> },
}

/// Encoding format of embedded ACIS 3D solid/region/body data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AcisFormat {
    /// Textual SAT (Standard ACIS Text) stored inline in DWG/DXF pre-R2013.
    Sat,
    /// Binary SAB (Standard ACIS Binary) stored inline (version 2) or in DataStorage (R2013+).
    Sab,
}

/// Single wireframe curve stored alongside ACIS entities.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AcisWire {
    pub wire_type: u8,
    pub selection_marker: i32,
    pub color: i16,
    pub acis_index: i32,
    pub points: Vec<Point3>,
    pub transform: Option<AcisTransform>,
}

/// Optional wireframe transform matrix attached to an ACIS wire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AcisTransform {
    pub x_axis: Point3,
    pub y_axis: Point3,
    pub z_axis: Point3,
    pub translation: Point3,
    pub scale: f64,
    pub has_rotation: bool,
    pub has_reflection: bool,
    pub has_shear: bool,
}

/// Optional silhouette display cache attached to an ACIS entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AcisSilhouette {
    pub vp_id: i32,
    pub vp_target: Point3,
    pub vp_dir_from_target: Point3,
    pub vp_up_dir: Point3,
    pub vp_perspective: bool,
    pub wires: Vec<AcisWire>,
}

/// Complete ACIS payload for `REGION`, `3DSOLID`, and `BODY` entities.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AcisEntityData {
    pub empty: bool,
    pub unknown_bit: bool,
    pub version: i16,
    pub format: Option<AcisFormat>,
    /// SAT lines (unobfuscated ASCII) if `format == Some(AcisFormat::Sat)`.
    pub sat_lines: Vec<String>,
    /// Raw SAB bytes (beginning with `"ACIS BinaryFile"`) if `format == Some(AcisFormat::Sab)`.
    pub sab_bytes: Vec<u8>,
    pub wireframe_data_present: bool,
    pub point_present: bool,
    pub point: Point3,
    pub num_isolines: i32,
    pub isolines_present: bool,
    pub wires: Vec<AcisWire>,
    pub silhouettes: Vec<AcisSilhouette>,
    pub history_handle: Option<Handle>,
}
