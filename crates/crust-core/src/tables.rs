//! AutoCAD symbol tables and table records (`BLOCK_RECORD`, `LAYER`, `STYLE`, `LTYPE`, `VIEW`, `UCS`, `VPORT`, `APPID`, `DIMSTYLE`).

use crate::handle::Handle;
use crate::header::DimVars;
use crate::math::{Point2, Point3, Vec3};
use crate::style::{Color, LineWeight, Transparency};
use crate::xdata::ExtendedData;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// Common interface implemented by all AutoCAD symbol table records.
pub trait TableRecord {
    fn handle(&self) -> Handle;
    fn set_handle(&mut self, handle: Handle);
    fn owner_handle(&self) -> Handle;
    fn set_owner_handle(&mut self, owner: Handle);
    fn name(&self) -> &str;
}

/// Generic symbol table container pairing a table control handle with ordered records.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SymbolTable<T: TableRecord> {
    /// Handle of the table header/control object (`AcDb*Table`).
    pub handle: Handle,
    /// Owner handle (typically `Handle::NULL` or root database).
    pub owner_handle: Handle,
    /// Table-level XDATA/EED (e.g. from `DIMSTYLE` control table).
    pub xdata: ExtendedData,
    /// Preserved records indexed by handle in deterministic insertion order.
    records: IndexMap<Handle, T>,
}

impl<T: TableRecord> Default for SymbolTable<T> {
    fn default() -> Self {
        Self {
            handle: Handle::NULL,
            owner_handle: Handle::NULL,
            xdata: ExtendedData::default(),
            records: IndexMap::new(),
        }
    }
}

impl<T: TableRecord> SymbolTable<T> {
    pub fn new(handle: Handle) -> Self {
        Self {
            handle,
            owner_handle: Handle::NULL,
            xdata: ExtendedData::default(),
            records: IndexMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Inserts or replaces a record by its handle.
    pub fn insert(&mut self, mut record: T) -> Handle {
        if record.owner_handle().is_null() && !self.handle.is_null() {
            record.set_owner_handle(self.handle);
        }
        let h = record.handle();
        self.records.insert(h, record);
        h
    }

    /// Looks up a record by handle.
    pub fn get(&self, handle: Handle) -> Option<&T> {
        self.records.get(&handle)
    }

    /// Looks up a mutable record by handle.
    pub fn get_mut(&mut self, handle: Handle) -> Option<&mut T> {
        self.records.get_mut(&handle)
    }

    /// Looks up the first record matching `name` (ASCII case-insensitive).
    pub fn get_by_name(&self, name: &str) -> Option<&T> {
        self.records
            .values()
            .find(|r| r.name().eq_ignore_ascii_case(name))
    }

    /// Looks up a mutable record matching `name` (ASCII case-insensitive).
    pub fn get_by_name_mut(&mut self, name: &str) -> Option<&mut T> {
        self.records
            .values_mut()
            .find(|r| r.name().eq_ignore_ascii_case(name))
    }

    /// Returns true if a record with `name` exists (ASCII case-insensitive).
    pub fn contains_name(&self, name: &str) -> bool {
        self.get_by_name(name).is_some()
    }

    /// Removes a record by handle, returning it if present.
    pub fn remove(&mut self, handle: Handle) -> Option<T> {
        self.records.shift_remove(&handle)
    }

    /// Iterates over all records in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.records.values()
    }

    /// Mutably iterates over all records in insertion order.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.records.values_mut()
    }

    /// Returns all record handles in insertion order.
    pub fn handles(&self) -> Vec<Handle> {
        self.records.keys().copied().collect()
    }

    /// Clears all records while keeping the control handle.
    pub fn clear(&mut self) {
        self.records.clear();
    }
}

/// `BLOCK_RECORD` (`AcDbBlockTableRecord`) defining Model Space, Paper Space, or a named block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlockRecord {
    pub handle: Handle,
    pub owner_handle: Handle,
    pub name: String,
    /// Block flags bitmask (`1`=anonymous, `2`=has attributes, `4`=xref, `8`=overlay, `16`=extdep, `32`=resolved, `64`=referenced).
    pub flags: u16,
    /// Block insertion base point (from `BLOCK` header / entity).
    pub origin: Point3,
    pub xref_path: String,
    pub description: String,
    pub preview_icon: Vec<u8>,
    pub insert_units: i16,
    pub explodable: bool,
    pub scalability: u8,
    pub block_begin_handle: Handle,
    pub endblk_handle: Handle,
    /// Ordered handles of entities owned directly by this block record.
    pub entity_handles: Vec<Handle>,
    /// Handles of `INSERT` entities referencing this block (R2004+ metadata).
    pub insert_handles: Vec<Handle>,
    pub layout_handle: Handle,
    pub is_anonymous: bool,
    pub has_attributes: bool,
    pub is_xref: bool,
    pub xref_is_overlaid: bool,
    pub is_loaded: bool,
    pub xdata: ExtendedData,
}

impl Default for BlockRecord {
    fn default() -> Self {
        Self {
            handle: Handle::NULL,
            owner_handle: Handle::NULL,
            name: String::new(),
            flags: 0,
            origin: Point3::ZERO,
            xref_path: String::new(),
            description: String::new(),
            preview_icon: Vec::new(),
            insert_units: 0,
            explodable: true,
            scalability: 1,
            block_begin_handle: Handle::NULL,
            endblk_handle: Handle::NULL,
            entity_handles: Vec::new(),
            insert_handles: Vec::new(),
            layout_handle: Handle::NULL,
            is_anonymous: false,
            has_attributes: false,
            is_xref: false,
            xref_is_overlaid: false,
            is_loaded: true,
            xdata: ExtendedData::default(),
        }
    }
}

impl BlockRecord {
    /// Returns true if this block is the Model Space block (`*Model_Space`).
    pub fn is_model_space(&self) -> bool {
        self.name.eq_ignore_ascii_case("*Model_Space")
    }

    /// Returns true if this block is a Paper Space layout block (`*Paper_Space*`).
    pub fn is_paper_space(&self) -> bool {
        self.name.len() >= 12
            && self.name[..12].eq_ignore_ascii_case("*Paper_Space")
    }
}

impl TableRecord for BlockRecord {
    fn handle(&self) -> Handle {
        self.handle
    }
    fn set_handle(&mut self, handle: Handle) {
        self.handle = handle;
    }
    fn owner_handle(&self) -> Handle {
        self.owner_handle
    }
    fn set_owner_handle(&mut self, owner: Handle) {
        self.owner_handle = owner;
    }
    fn name(&self) -> &str {
        &self.name
    }
}

/// `LAYER` (`AcDbLayerTableRecord`) symbol table entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub handle: Handle,
    pub owner_handle: Handle,
    pub name: String,
    pub flags: u16,
    pub color: Color,
    pub is_on: bool,
    pub is_frozen: bool,
    pub is_frozen_in_new_vp: bool,
    pub is_locked: bool,
    pub plottable: bool,
    pub lineweight: LineWeight,
    pub transparency: Transparency,
    pub linetype_name: String,
    pub linetype_handle: Handle,
    pub plotstyle_handle: Handle,
    pub material_handle: Handle,
    pub description: String,
    pub xdata: ExtendedData,
}

impl Default for Layer {
    fn default() -> Self {
        Self {
            handle: Handle::NULL,
            owner_handle: Handle::NULL,
            name: "0".to_string(),
            flags: 0,
            color: Color::WHITE,
            is_on: true,
            is_frozen: false,
            is_frozen_in_new_vp: false,
            is_locked: false,
            plottable: true,
            lineweight: LineWeight::Default,
            transparency: Transparency::ByLayer,
            linetype_name: "CONTINUOUS".to_string(),
            linetype_handle: Handle::NULL,
            plotstyle_handle: Handle::NULL,
            material_handle: Handle::NULL,
            description: String::new(),
            xdata: ExtendedData::default(),
        }
    }
}

impl TableRecord for Layer {
    fn handle(&self) -> Handle {
        self.handle
    }
    fn set_handle(&mut self, handle: Handle) {
        self.handle = handle;
    }
    fn owner_handle(&self) -> Handle {
        self.owner_handle
    }
    fn set_owner_handle(&mut self, owner: Handle) {
        self.owner_handle = owner;
    }
    fn name(&self) -> &str {
        &self.name
    }
}

/// `STYLE` (`AcDbTextStyleTableRecord`) text style / SHX / TTF font descriptor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    pub handle: Handle,
    pub owner_handle: Handle,
    pub name: String,
    pub flags: u16,
    pub is_shape_file: bool,
    pub is_vertical: bool,
    pub fixed_height: f64,
    pub width_factor: f64,
    pub oblique_angle: f64,
    /// Generation flags (`2` = mirrored in X, `4` = upside down).
    pub text_gen_flags: u8,
    pub last_height: f64,
    pub font_file: String,
    pub bigfont_file: String,
    pub ttf_family: Option<String>,
    pub ttf_flags: u32,
    pub xdata: ExtendedData,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            handle: Handle::NULL,
            owner_handle: Handle::NULL,
            name: "STANDARD".to_string(),
            flags: 0,
            is_shape_file: false,
            is_vertical: false,
            fixed_height: 0.0,
            width_factor: 1.0,
            oblique_angle: 0.0,
            text_gen_flags: 0,
            last_height: 0.2,
            font_file: "txt".to_string(),
            bigfont_file: String::new(),
            ttf_family: None,
            ttf_flags: 0,
            xdata: ExtendedData::default(),
        }
    }
}

impl TableRecord for TextStyle {
    fn handle(&self) -> Handle {
        self.handle
    }
    fn set_handle(&mut self, handle: Handle) {
        self.handle = handle;
    }
    fn owner_handle(&self) -> Handle {
        self.owner_handle
    }
    fn set_owner_handle(&mut self, owner: Handle) {
        self.owner_handle = owner;
    }
    fn name(&self) -> &str {
        &self.name
    }
}

/// Single dash/space/shape/text segment within a [`Linetype`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinetypeDash {
    /// Positive = dash, negative = space, zero = dot.
    pub length: f64,
    /// Complex linetype flags (`1`=abs rotation, `2`=text, `4`=shape).
    pub complex_flags: i16,
    pub shape_number: i16,
    pub style_handle: Handle,
    pub scale: f64,
    pub rotation: f64,
    pub is_absolute_rotation: bool,
    pub offset: Point2,
    pub text: String,
}

impl Default for LinetypeDash {
    fn default() -> Self {
        Self {
            length: 0.0,
            complex_flags: 0,
            shape_number: 0,
            style_handle: Handle::NULL,
            scale: 1.0,
            rotation: 0.0,
            is_absolute_rotation: false,
            offset: Point2::ZERO,
            text: String::new(),
        }
    }
}

/// `LTYPE` (`AcDbLinetypeTableRecord`) line pattern definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Linetype {
    pub handle: Handle,
    pub owner_handle: Handle,
    pub name: String,
    pub flags: u16,
    pub description: String,
    pub pattern_length: f64,
    pub alignment: char,
    pub dashes: Vec<LinetypeDash>,
    pub xdata: ExtendedData,
}

impl Default for Linetype {
    fn default() -> Self {
        Self {
            handle: Handle::NULL,
            owner_handle: Handle::NULL,
            name: "CONTINUOUS".to_string(),
            flags: 0,
            description: "Solid line".to_string(),
            pattern_length: 0.0,
            alignment: 'A',
            dashes: Vec::new(),
            xdata: ExtendedData::default(),
        }
    }
}

impl TableRecord for Linetype {
    fn handle(&self) -> Handle {
        self.handle
    }
    fn set_handle(&mut self, handle: Handle) {
        self.handle = handle;
    }
    fn owner_handle(&self) -> Handle {
        self.owner_handle
    }
    fn set_owner_handle(&mut self, owner: Handle) {
        self.owner_handle = owner;
    }
    fn name(&self) -> &str {
        &self.name
    }
}

/// `VIEW` (`AcDbViewTableRecord`) named view definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub handle: Handle,
    pub owner_handle: Handle,
    pub name: String,
    pub flags: u16,
    pub view_height: f64,
    pub view_width: f64,
    pub view_center: Point2,
    pub view_dir: Vec3,
    pub target: Point3,
    pub lens_length: f64,
    pub front_clip: f64,
    pub back_clip: f64,
    pub twist_angle: f64,
    pub view_mode: u16,
    pub render_mode: u8,
    pub is_pspace: bool,
    pub has_associated_ucs: bool,
    pub ucs_origin: Point3,
    pub ucs_xdir: Vec3,
    pub ucs_ydir: Vec3,
    pub ucs_ortho_type: i16,
    pub ucs_elevation: f64,
    pub ucs_handle: Handle,
    pub ucs_base_handle: Handle,
    pub camera_plottable: bool,
    pub background_handle: Handle,
    pub visualstyle_handle: Handle,
    pub sun_handle: Handle,
    pub xdata: ExtendedData,
}

impl Default for View {
    fn default() -> Self {
        Self {
            handle: Handle::NULL,
            owner_handle: Handle::NULL,
            name: String::new(),
            flags: 0,
            view_height: 10.0,
            view_width: 10.0,
            view_center: Point2::ZERO,
            view_dir: Vec3::Z_AXIS,
            target: Point3::ZERO,
            lens_length: 50.0,
            front_clip: 0.0,
            back_clip: 0.0,
            twist_angle: 0.0,
            view_mode: 0,
            render_mode: 0,
            is_pspace: false,
            has_associated_ucs: false,
            ucs_origin: Point3::ZERO,
            ucs_xdir: Vec3::X_AXIS,
            ucs_ydir: Vec3::Y_AXIS,
            ucs_ortho_type: 0,
            ucs_elevation: 0.0,
            ucs_handle: Handle::NULL,
            ucs_base_handle: Handle::NULL,
            camera_plottable: false,
            background_handle: Handle::NULL,
            visualstyle_handle: Handle::NULL,
            sun_handle: Handle::NULL,
            xdata: ExtendedData::default(),
        }
    }
}

impl TableRecord for View {
    fn handle(&self) -> Handle {
        self.handle
    }
    fn set_handle(&mut self, handle: Handle) {
        self.handle = handle;
    }
    fn owner_handle(&self) -> Handle {
        self.owner_handle
    }
    fn set_owner_handle(&mut self, owner: Handle) {
        self.owner_handle = owner;
    }
    fn name(&self) -> &str {
        &self.name
    }
}

/// `UCS` (`AcDbUCSTableRecord`) user coordinate system definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ucs {
    pub handle: Handle,
    pub owner_handle: Handle,
    pub name: String,
    pub flags: u16,
    pub origin: Point3,
    pub x_axis: Vec3,
    pub y_axis: Vec3,
    pub elevation: f64,
    pub ortho_view_type: i16,
    pub ortho_origin: Point3,
    pub base_ucs_handle: Handle,
    pub xdata: ExtendedData,
}

impl Default for Ucs {
    fn default() -> Self {
        Self {
            handle: Handle::NULL,
            owner_handle: Handle::NULL,
            name: String::new(),
            flags: 0,
            origin: Point3::ZERO,
            x_axis: Vec3::X_AXIS,
            y_axis: Vec3::Y_AXIS,
            elevation: 0.0,
            ortho_view_type: 0,
            ortho_origin: Point3::ZERO,
            base_ucs_handle: Handle::NULL,
            xdata: ExtendedData::default(),
        }
    }
}

impl TableRecord for Ucs {
    fn handle(&self) -> Handle {
        self.handle
    }
    fn set_handle(&mut self, handle: Handle) {
        self.handle = handle;
    }
    fn owner_handle(&self) -> Handle {
        self.owner_handle
    }
    fn set_owner_handle(&mut self, owner: Handle) {
        self.owner_handle = owner;
    }
    fn name(&self) -> &str {
        &self.name
    }
}

/// `VPORT` (`AcDbViewportTableRecord`) model-space viewport configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Vport {
    pub handle: Handle,
    pub owner_handle: Handle,
    pub name: String,
    pub flags: u16,
    pub view_height: f64,
    pub aspect_ratio: f64,
    pub view_center: Point2,
    pub view_target: Point3,
    pub view_dir: Vec3,
    pub twist_angle: f64,
    pub lens_length: f64,
    pub front_clip: f64,
    pub back_clip: f64,
    pub snap_base: Point2,
    pub snap_spacing: Point2,
    pub grid_spacing: Point2,
    pub lower_left: Point2,
    pub upper_right: Point2,
    pub circle_zoom: i16,
    pub grid_flags: u16,
    pub grid_major: i16,
    pub snap_isopair: i16,
    pub snap_style: bool,
    pub snap_on: bool,
    pub grid_on: bool,
    pub view_mode: u16,
    pub ucs_follow: bool,
    pub ucs_icon: u8,
    pub ucs_origin: Point3,
    pub ucs_xdir: Vec3,
    pub ucs_ydir: Vec3,
    pub ucs_elevation: f64,
    pub ucs_ortho_type: i16,
    pub ucs_handle: Handle,
    pub ucs_base_handle: Handle,
    pub render_mode: u8,
    pub default_lighting: bool,
    pub default_lighting_type: u8,
    pub brightness: f64,
    pub contrast: f64,
    pub ambient_color: Color,
    pub background_handle: Handle,
    pub visualstyle_handle: Handle,
    pub sun_handle: Handle,
    pub xdata: ExtendedData,
}

impl Default for Vport {
    fn default() -> Self {
        Self {
            handle: Handle::NULL,
            owner_handle: Handle::NULL,
            name: "*Active".to_string(),
            flags: 0,
            view_height: 10.0,
            aspect_ratio: 1.5,
            view_center: Point2::ZERO,
            view_target: Point3::ZERO,
            view_dir: Vec3::Z_AXIS,
            twist_angle: 0.0,
            lens_length: 50.0,
            front_clip: 0.0,
            back_clip: 0.0,
            snap_base: Point2::ZERO,
            snap_spacing: Point2::new(0.5, 0.5),
            grid_spacing: Point2::new(0.5, 0.5),
            lower_left: Point2::ZERO,
            upper_right: Point2::new(1.0, 1.0),
            circle_zoom: 1000,
            grid_flags: 0,
            grid_major: 5,
            snap_isopair: 0,
            snap_style: false,
            snap_on: false,
            grid_on: true,
            view_mode: 0,
            ucs_follow: false,
            ucs_icon: 3,
            ucs_origin: Point3::ZERO,
            ucs_xdir: Vec3::X_AXIS,
            ucs_ydir: Vec3::Y_AXIS,
            ucs_elevation: 0.0,
            ucs_ortho_type: 0,
            ucs_handle: Handle::NULL,
            ucs_base_handle: Handle::NULL,
            render_mode: 0,
            default_lighting: true,
            default_lighting_type: 1,
            brightness: 0.0,
            contrast: 0.0,
            ambient_color: Color::Index(0),
            background_handle: Handle::NULL,
            visualstyle_handle: Handle::NULL,
            sun_handle: Handle::NULL,
            xdata: ExtendedData::default(),
        }
    }
}

impl TableRecord for Vport {
    fn handle(&self) -> Handle {
        self.handle
    }
    fn set_handle(&mut self, handle: Handle) {
        self.handle = handle;
    }
    fn owner_handle(&self) -> Handle {
        self.owner_handle
    }
    fn set_owner_handle(&mut self, owner: Handle) {
        self.owner_handle = owner;
    }
    fn name(&self) -> &str {
        &self.name
    }
}

/// `APPID` (`AcDbRegAppTableRecord`) registered XDATA/EED application identifier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppId {
    pub handle: Handle,
    pub owner_handle: Handle,
    pub name: String,
    pub flags: u16,
    pub no_save: bool,
    pub xdata: ExtendedData,
}

impl Default for AppId {
    fn default() -> Self {
        Self {
            handle: Handle::NULL,
            owner_handle: Handle::NULL,
            name: "ACAD".to_string(),
            flags: 0,
            no_save: false,
            xdata: ExtendedData::default(),
        }
    }
}

impl TableRecord for AppId {
    fn handle(&self) -> Handle {
        self.handle
    }
    fn set_handle(&mut self, handle: Handle) {
        self.handle = handle;
    }
    fn owner_handle(&self) -> Handle {
        self.owner_handle
    }
    fn set_owner_handle(&mut self, owner: Handle) {
        self.owner_handle = owner;
    }
    fn name(&self) -> &str {
        &self.name
    }
}

/// `DIMSTYLE` (`AcDbDimStyleTableRecord`) dimension style definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DimStyle {
    pub handle: Handle,
    pub owner_handle: Handle,
    pub name: String,
    pub flags: u16,
    pub vars: DimVars,
    pub xdata: ExtendedData,
}

impl Default for DimStyle {
    fn default() -> Self {
        Self {
            handle: Handle::NULL,
            owner_handle: Handle::NULL,
            name: "STANDARD".to_string(),
            flags: 0,
            vars: DimVars::default(),
            xdata: ExtendedData::default(),
        }
    }
}

impl TableRecord for DimStyle {
    fn handle(&self) -> Handle {
        self.handle
    }
    fn set_handle(&mut self, handle: Handle) {
        self.handle = handle;
    }
    fn owner_handle(&self) -> Handle {
        self.owner_handle
    }
    fn set_owner_handle(&mut self, owner: Handle) {
        self.owner_handle = owner;
    }
    fn name(&self) -> &str {
        &self.name
    }
}
