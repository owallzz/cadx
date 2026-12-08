//! Non-graphical database objects (`OBJECTS` section) and R2013+ `ACDSDATA` storage.

use crate::handle::Handle;
use crate::math::{Mat4, Point2, Point3, Vec3};
use crate::style::Color;
use crate::xdata::ExtendedData;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// Strongly-typed value inside a DXF tagged group pair (used by `XRECORD` and custom objects).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DxfValue {
    String(String),
    Int16(i16),
    Int32(i32),
    Int64(i64),
    Real(f64),
    Bool(bool),
    Handle(Handle),
    Binary(Vec<u8>),
}

/// Tagged `(group_code, value)` pair inside an `XRECORD` or generic object payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GroupPair {
    pub code: i32,
    pub value: DxfValue,
}

impl GroupPair {
    pub fn new(code: i32, value: DxfValue) -> Self {
        Self { code, value }
    }

    pub fn string(code: i32, s: impl Into<String>) -> Self {
        Self {
            code,
            value: DxfValue::String(s.into()),
        }
    }

    pub fn i16(code: i32, v: i16) -> Self {
        Self {
            code,
            value: DxfValue::Int16(v),
        }
    }

    pub fn i32(code: i32, v: i32) -> Self {
        Self {
            code,
            value: DxfValue::Int32(v),
        }
    }

    pub fn real(code: i32, v: f64) -> Self {
        Self {
            code,
            value: DxfValue::Real(v),
        }
    }

    pub fn handle(code: i32, h: Handle) -> Self {
        Self {
            code,
            value: DxfValue::Handle(h),
        }
    }
}

/// Common database header shared by non-graphical objects.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CadObjectCommon {
    pub handle: Handle,
    pub owner_handle: Handle,
    pub reactors: Vec<Handle>,
    pub xdic_handle: Handle,
    pub xdata: ExtendedData,
}

/// Complete non-graphical AutoCAD database object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CadObject {
    pub common: CadObjectCommon,
    pub kind: CadObjectKind,
}

impl CadObject {
    pub fn new(handle: Handle, owner_handle: Handle, kind: CadObjectKind) -> Self {
        Self {
            common: CadObjectCommon {
                handle,
                owner_handle,
                ..Default::default()
            },
            kind,
        }
    }

    pub fn handle(&self) -> Handle {
        self.common.handle
    }

    pub fn type_name(&self) -> &'static str {
        self.kind.type_name()
    }
}

/// Variant types for non-graphical AutoCAD objects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CadObjectKind {
    Dictionary(DictionaryObject),
    DictionaryWithDefault(DictionaryWithDefaultObject),
    XRecord(XRecordObject),
    Placeholder,
    Layout(LayoutObject),
    PlotSettings(PlotSettingsObject),
    MLineStyle(MLineStyleObject),
    Group(GroupObject),
    DictionaryVar(DictionaryVarObject),
    SortEntsTable(SortEntsTableObject),
    ImageDef(ImageDefObject),
    ImageDefReactor(ImageDefReactorObject),
    UnderlayDefinition(UnderlayDefinitionObject),
    SpatialFilter(SpatialFilterObject),
    Scale(ScaleObject),
    MLeaderStyle(MLeaderStyleObject),
    TableStyle(TableStyleObject),
    Material(MaterialObject),
    VisualStyle(VisualStyleObject),
    ProxyObject(ProxyObjectData),
}

impl CadObjectKind {
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Dictionary(_) => "DICTIONARY",
            Self::DictionaryWithDefault(_) => "ACDBDICTIONARYWDFLT",
            Self::XRecord(_) => "XRECORD",
            Self::Placeholder => "ACDBPLACEHOLDER",
            Self::Layout(_) => "LAYOUT",
            Self::PlotSettings(_) => "PLOTSETTINGS",
            Self::MLineStyle(_) => "MLINESTYLE",
            Self::Group(_) => "GROUP",
            Self::DictionaryVar(_) => "DICTIONARYVAR",
            Self::SortEntsTable(_) => "SORTENTSTABLE",
            Self::ImageDef(_) => "IMAGEDEF",
            Self::ImageDefReactor(_) => "IMAGEDEF_REACTOR",
            Self::UnderlayDefinition(u) => match u.kind {
                crate::entities::UnderlayKind::Pdf => "PDFDEFINITION",
                crate::entities::UnderlayKind::Dwf => "DWFDEFINITION",
                crate::entities::UnderlayKind::Dgn => "DGNDEFINITION",
            },
            Self::SpatialFilter(_) => "SPATIAL_FILTER",
            Self::Scale(_) => "SCALE",
            Self::MLeaderStyle(_) => "MLEADERSTYLE",
            Self::TableStyle(_) => "TABLESTYLE",
            Self::Material(_) => "MATERIAL",
            Self::VisualStyle(_) => "VISUALSTYLE",
            Self::ProxyObject(_) => "ACAD_PROXY_OBJECT",
        }
    }
}

/// `DICTIONARY` object mapping string keys to child object handles.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct DictionaryObject {
    pub hard_owner: bool,
    pub duplicate_cloning: u16,
    pub entries: IndexMap<String, Handle>,
}

/// `ACDBDICTIONARYWDFLT` dictionary with a default fallback entry handle.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct DictionaryWithDefaultObject {
    pub dictionary: DictionaryObject,
    pub default_handle: Handle,
}

/// `XRECORD` arbitrary tagged data record (`1..=369`, `1000..=1071`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct XRecordObject {
    pub duplicate_cloning: u16,
    pub entries: Vec<GroupPair>,
}

/// `PLOTSETTINGS` page & plot device configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlotSettingsObject {
    pub page_setup_name: String,
    pub printer_name: String,
    pub paper_size: String,
    pub plot_view_name: String,
    pub left_margin: f64,
    pub bottom_margin: f64,
    pub right_margin: f64,
    pub top_margin: f64,
    pub paper_width: f64,
    pub paper_height: f64,
    pub plot_origin: Point2,
    pub window_min: Point2,
    pub window_max: Point2,
    pub scale_numerator: f64,
    pub scale_denominator: f64,
    pub flags: i32,
    pub paper_units: i16,
    pub plot_rotation: i16,
    pub plot_type: i16,
    pub current_style_sheet: String,
    pub standard_scale_type: i16,
    pub shade_plot_mode: i16,
    pub shade_plot_res_level: i16,
    pub shade_plot_custom_dpi: i16,
    pub paper_image_origin: Point2,
    pub shade_plot_handle: Handle,
}

impl Default for PlotSettingsObject {
    fn default() -> Self {
        Self {
            page_setup_name: String::new(),
            printer_name: "none_device".to_string(),
            paper_size: "ANSI_expand_A_(8.50_x_11.00_Inches)".to_string(),
            plot_view_name: String::new(),
            left_margin: 7.5,
            bottom_margin: 20.0,
            right_margin: 7.5,
            top_margin: 20.0,
            paper_width: 215.9,
            paper_height: 279.4,
            plot_origin: Point2::ZERO,
            window_min: Point2::ZERO,
            window_max: Point2::ZERO,
            scale_numerator: 1.0,
            scale_denominator: 1.0,
            flags: 688,
            paper_units: 0,
            plot_rotation: 0,
            plot_type: 5,
            current_style_sheet: String::new(),
            standard_scale_type: 16,
            shade_plot_mode: 0,
            shade_plot_res_level: 2,
            shade_plot_custom_dpi: 300,
            paper_image_origin: Point2::ZERO,
            shade_plot_handle: Handle::NULL,
        }
    }
}

/// `LAYOUT` object representing Model Space or a Paper Space layout tab.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutObject {
    pub plot_settings: PlotSettingsObject,
    pub name: String,
    pub control_flags: i16,
    pub tab_order: i32,
    pub limmin: Point2,
    pub limmax: Point2,
    pub insbase: Point3,
    pub extmin: Point3,
    pub extmax: Point3,
    pub elevation: f64,
    pub ucs_origin: Point3,
    pub ucs_xdir: Vec3,
    pub ucs_ydir: Vec3,
    pub ucs_ortho_type: i16,
    pub block_record_handle: Handle,
    pub last_viewport_handle: Handle,
    pub ucs_handle: Handle,
    pub base_ucs_handle: Handle,
}

impl Default for LayoutObject {
    fn default() -> Self {
        Self {
            plot_settings: PlotSettingsObject::default(),
            name: "Model".to_string(),
            control_flags: 0,
            tab_order: 0,
            limmin: Point2::ZERO,
            limmax: Point2::new(12.0, 9.0),
            insbase: Point3::ZERO,
            extmin: Point3::new(1e20, 1e20, 1e20),
            extmax: Point3::new(-1e20, -1e20, -1e20),
            elevation: 0.0,
            ucs_origin: Point3::ZERO,
            ucs_xdir: Vec3::X_AXIS,
            ucs_ydir: Vec3::Y_AXIS,
            ucs_ortho_type: 0,
            block_record_handle: Handle::NULL,
            last_viewport_handle: Handle::NULL,
            ucs_handle: Handle::NULL,
            base_ucs_handle: Handle::NULL,
        }
    }
}

/// Single element line inside an [`MLineStyleObject`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MLineStyleElement {
    pub offset: f64,
    pub color: Color,
    pub linetype_index: i16,
    pub linetype_name: String,
}

impl Default for MLineStyleElement {
    fn default() -> Self {
        Self {
            offset: 0.0,
            color: Color::ByLayer,
            linetype_index: 32767,
            linetype_name: "BYLAYER".to_string(),
        }
    }
}

/// `MLINESTYLE` definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MLineStyleObject {
    pub name: String,
    pub flags: i16,
    pub description: String,
    pub fill_color: Color,
    pub start_angle: f64,
    pub end_angle: f64,
    pub elements: Vec<MLineStyleElement>,
}

impl Default for MLineStyleObject {
    fn default() -> Self {
        Self {
            name: "STANDARD".to_string(),
            flags: 0,
            description: String::new(),
            fill_color: Color::ByBlock,
            start_angle: std::f64::consts::FRAC_PI_2,
            end_angle: std::f64::consts::FRAC_PI_2,
            elements: vec![
                MLineStyleElement {
                    offset: 0.5,
                    ..Default::default()
                },
                MLineStyleElement {
                    offset: -0.5,
                    ..Default::default()
                },
            ],
        }
    }
}

/// `GROUP` named selection group.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct GroupObject {
    pub description: String,
    pub unnamed: bool,
    pub selectable: bool,
    pub entity_handles: Vec<Handle>,
}

/// `DICTIONARYVAR` simple key-value dictionary variable.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct DictionaryVarObject {
    pub schema: u8,
    pub value: String,
}

/// `SORTENTSTABLE` draw-order mapping (`(sort_handle, entity_handle)`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SortEntsTableObject {
    pub block_handle: Handle,
    pub entries: Vec<(Handle, Handle)>,
}

/// `IMAGEDEF` external raster image definition.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ImageDefObject {
    pub class_version: i32,
    pub file_path: String,
    pub image_size: Point2,
    pub pixel_size: Point2,
    pub loaded: bool,
    pub resolution_units: i16,
}

/// `IMAGEDEF_REACTOR` associating a raster image entity with its `IMAGEDEF`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ImageDefReactorObject {
    pub class_version: i32,
    pub image_handle: Handle,
}

/// `PDFDEFINITION`, `DWFDEFINITION`, or `DGNDEFINITION`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct UnderlayDefinitionObject {
    pub kind: crate::entities::UnderlayKind,
    pub file_path: String,
    pub item_name: String,
}

/// `SPATIAL_FILTER` xref/block clipping boundary.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SpatialFilterObject {
    pub clip_points: Vec<Point2>,
    pub extrusion: Vec3,
    pub origin: Point3,
    pub display_boundary: bool,
    pub front_clip: Option<f64>,
    pub back_clip: Option<f64>,
    pub inverse_matrix: Mat4,
    pub transform_matrix: Mat4,
}

/// Annotation `SCALE` object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScaleObject {
    pub name: String,
    pub paper_units: f64,
    pub drawing_units: f64,
    pub is_unit_scale: bool,
}

impl Default for ScaleObject {
    fn default() -> Self {
        Self {
            name: "1:1".to_string(),
            paper_units: 1.0,
            drawing_units: 1.0,
            is_unit_scale: true,
        }
    }
}

/// `MLEADERSTYLE` definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MLeaderStyleObject {
    pub name: String,
    pub content_type: i16,
    pub leader_type: i16,
    pub line_color: Color,
    pub text_style_handle: Handle,
    pub text_height: f64,
    pub text_color: Color,
    pub arrow_size: f64,
    pub dogleg_length: f64,
    pub scale: f64,
    pub properties: Vec<GroupPair>,
}

impl Default for MLeaderStyleObject {
    fn default() -> Self {
        Self {
            name: "Standard".to_string(),
            content_type: 2,
            leader_type: 1,
            line_color: Color::ByBlock,
            text_style_handle: Handle::NULL,
            text_height: 0.18,
            text_color: Color::ByBlock,
            arrow_size: 0.18,
            dogleg_length: 0.36,
            scale: 1.0,
            properties: Vec::new(),
        }
    }
}

/// `TABLESTYLE` definition.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TableStyleObject {
    pub name: String,
    pub description: String,
    pub flow_direction: i16,
    pub flags: i16,
    pub horz_margin: f64,
    pub vert_margin: f64,
    pub properties: Vec<GroupPair>,
}

/// `MATERIAL` PBR / legacy rendering material.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MaterialObject {
    pub name: String,
    pub description: String,
    pub properties: Vec<GroupPair>,
}

/// `VISUALSTYLE` viewport shading style.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct VisualStyleObject {
    pub description: String,
    pub style_type: i16,
    pub properties: Vec<GroupPair>,
}

/// Lossless preservation container for unrecognized or proxy non-graphical objects.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ProxyObjectData {
    pub class_id: u16,
    pub dxf_name: String,
    pub cpp_class_name: String,
    pub app_class_id: u32,
    pub orig_data_format_is_dxf: bool,
    pub raw_dwg_bits: Option<Vec<u8>>,
    pub raw_dwg_bit_size: u32,
    pub raw_dxf_pairs: Vec<GroupPair>,
    pub references: Vec<Handle>,
}

/// R2013+ `ACDSDATA` / `AcDb:AcDsPrototype_1b` record linking binary SAB ACIS geometry to handles.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AcDsRecord {
    pub schema_name: String,
    pub entity_handle: Handle,
    pub asm_data: Vec<u8>,
    pub raw_properties: Vec<(String, Vec<u8>)>,
}

/// Container for the R2013+ `ACDSDATA` section / `AcDb:AcDsPrototype_1b` stream.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AcDsDataStorage {
    pub records: Vec<AcDsRecord>,
    pub raw_blob: Vec<u8>,
}
