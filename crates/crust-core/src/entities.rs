//! All AutoCAD drawing entities, grouped cleanly by geometry, annotation, dimensions, and proxy preservation.

use crate::handle::Handle;
use crate::math::{Point2, Point3, Vec3};
use crate::style::{Color, LineWeight, PlotStyleMode, Transparency};
use crate::xdata::{AcisEntityData, ExtendedData, ProxyGraphics};
use serde::{Deserialize, Serialize};

/// Common properties shared by all AutoCAD graphical entities (`AcDbEntity`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntityCommon {
    pub handle: Handle,
    pub owner_handle: Handle,
    pub layer: String,
    pub layer_handle: Handle,
    pub linetype: String,
    pub linetype_handle: Handle,
    pub color: Color,
    pub lineweight: LineWeight,
    pub transparency: Transparency,
    pub linetype_scale: f64,
    pub invisible: bool,
    pub in_paperspace: bool,
    pub plotstyle_mode: PlotStyleMode,
    pub plotstyle_handle: Handle,
    pub material_handle: Handle,
    pub shadow_mode: u8,
    pub reactors: Vec<Handle>,
    pub xdic_handle: Handle,
    pub proxy_graphics: Option<ProxyGraphics>,
    pub xdata: ExtendedData,
}

impl Default for EntityCommon {
    fn default() -> Self {
        Self {
            handle: Handle::NULL,
            owner_handle: Handle::NULL,
            layer: "0".to_string(),
            layer_handle: Handle::NULL,
            linetype: "BYLAYER".to_string(),
            linetype_handle: Handle::NULL,
            color: Color::ByLayer,
            lineweight: LineWeight::ByLayer,
            transparency: Transparency::ByLayer,
            linetype_scale: 1.0,
            invisible: false,
            in_paperspace: false,
            plotstyle_mode: PlotStyleMode::ByLayer,
            plotstyle_handle: Handle::NULL,
            material_handle: Handle::NULL,
            shadow_mode: 0,
            reactors: Vec::new(),
            xdic_handle: Handle::NULL,
            proxy_graphics: None,
            xdata: ExtendedData::default(),
        }
    }
}

/// Complete AutoCAD database entity combining common metadata and type-specific geometry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entity {
    pub common: EntityCommon,
    pub kind: EntityKind,
}

impl Entity {
    pub fn new(kind: EntityKind) -> Self {
        Self {
            common: EntityCommon::default(),
            kind,
        }
    }

    pub fn handle(&self) -> Handle {
        self.common.handle
    }

    pub fn layer(&self) -> &str {
        &self.common.layer
    }

    pub fn type_name(&self) -> &'static str {
        self.kind.type_name()
    }
}

/// Type-specific CAD entity variants.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum EntityKind {
    Point(PointEntity),
    Line(LineEntity),
    Circle(CircleEntity),
    Arc(ArcEntity),
    Ellipse(EllipseEntity),
    Ray(RayEntity),
    XLine(XLineEntity),
    Solid(SolidEntity),
    Trace(TraceEntity),
    Face3D(Face3DEntity),
    LwPolyline(LwPolylineEntity),
    Polyline2D(Polyline2DEntity),
    Polyline3D(Polyline3DEntity),
    PolygonMesh(PolygonMeshEntity),
    PolyfaceMesh(PolyfaceMeshEntity),
    Spline(SplineEntity),
    Text(TextEntity),
    MText(MTextEntity),
    Insert(InsertEntity),
    Attrib(AttribEntity),
    Attdef(AttdefEntity),
    Hatch(HatchEntity),
    Dimension(DimensionEntity),
    Leader(LeaderEntity),
    MLeader(MLeaderEntity),
    Tolerance(ToleranceEntity),
    MLine(MLineEntity),
    Viewport(ViewportEntity),
    Solid3D(AcisEntityData),
    Body(AcisEntityData),
    Region(AcisEntityData),
    Image(RasterImageEntity),
    Wipeout(RasterImageEntity),
    Table(TableEntity),
    Shape(ShapeEntity),
    Mesh(SubDMeshEntity),
    Ole2Frame(Ole2FrameEntity),
    Underlay(UnderlayEntity),
    ProxyEntity(ProxyEntityData),
}

impl EntityKind {
    /// Returns the canonical DXF entity name.
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Point(_) => "POINT",
            Self::Line(_) => "LINE",
            Self::Circle(_) => "CIRCLE",
            Self::Arc(_) => "ARC",
            Self::Ellipse(_) => "ELLIPSE",
            Self::Ray(_) => "RAY",
            Self::XLine(_) => "XLINE",
            Self::Solid(_) => "SOLID",
            Self::Trace(_) => "TRACE",
            Self::Face3D(_) => "3DFACE",
            Self::LwPolyline(_) => "LWPOLYLINE",
            Self::Polyline2D(_)
            | Self::Polyline3D(_)
            | Self::PolygonMesh(_)
            | Self::PolyfaceMesh(_) => "POLYLINE",
            Self::Spline(_) => "SPLINE",
            Self::Text(_) => "TEXT",
            Self::MText(_) => "MTEXT",
            Self::Insert(_) => "INSERT",
            Self::Attrib(_) => "ATTRIB",
            Self::Attdef(_) => "ATTDEF",
            Self::Hatch(_) => "HATCH",
            Self::Dimension(_) => "DIMENSION",
            Self::Leader(_) => "LEADER",
            Self::MLeader(_) => "MULTILEADER",
            Self::Tolerance(_) => "TOLERANCE",
            Self::MLine(_) => "MLINE",
            Self::Viewport(_) => "VIEWPORT",
            Self::Solid3D(_) => "3DSOLID",
            Self::Body(_) => "BODY",
            Self::Region(_) => "REGION",
            Self::Image(_) => "IMAGE",
            Self::Wipeout(_) => "WIPEOUT",
            Self::Table(_) => "ACAD_TABLE",
            Self::Shape(_) => "SHAPE",
            Self::Mesh(_) => "MESH",
            Self::Ole2Frame(_) => "OLE2FRAME",
            Self::Underlay(u) => match u.kind {
                UnderlayKind::Pdf => "PDFUNDERLAY",
                UnderlayKind::Dwf => "DWFUNDERLAY",
                UnderlayKind::Dgn => "DGNUNDERLAY",
            },
            Self::ProxyEntity(_) => "ACAD_PROXY_ENTITY",
        }
    }
}

/// `POINT` entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PointEntity {
    pub position: Point3,
    pub thickness: f64,
    pub extrusion: Vec3,
    pub x_axis_angle: f64,
}

impl Default for PointEntity {
    fn default() -> Self {
        Self {
            position: Point3::ZERO,
            thickness: 0.0,
            extrusion: Vec3::Z_AXIS,
            x_axis_angle: 0.0,
        }
    }
}

/// `LINE` entity (3D start and end points in WCS).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LineEntity {
    pub start: Point3,
    pub end: Point3,
    pub thickness: f64,
    pub extrusion: Vec3,
}

impl Default for LineEntity {
    fn default() -> Self {
        Self {
            start: Point3::ZERO,
            end: Point3::ZERO,
            thickness: 0.0,
            extrusion: Vec3::Z_AXIS,
        }
    }
}

/// `CIRCLE` entity (center stored in OCS coordinates).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CircleEntity {
    pub center: Point3,
    pub radius: f64,
    pub thickness: f64,
    pub extrusion: Vec3,
}

impl Default for CircleEntity {
    fn default() -> Self {
        Self {
            center: Point3::ZERO,
            radius: 1.0,
            thickness: 0.0,
            extrusion: Vec3::Z_AXIS,
        }
    }
}

/// `ARC` entity (center in OCS; angles in radians in the OCS XY plane).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArcEntity {
    pub center: Point3,
    pub radius: f64,
    pub start_angle: f64,
    pub end_angle: f64,
    pub thickness: f64,
    pub extrusion: Vec3,
}

impl Default for ArcEntity {
    fn default() -> Self {
        Self {
            center: Point3::ZERO,
            radius: 1.0,
            start_angle: 0.0,
            end_angle: std::f64::consts::PI,
            thickness: 0.0,
            extrusion: Vec3::Z_AXIS,
        }
    }
}

/// `ELLIPSE` entity (center & major axis endpoint offset in WCS; parameters in radians `[0..2pi]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EllipseEntity {
    pub center: Point3,
    pub major_axis: Vec3,
    pub extrusion: Vec3,
    pub minor_ratio: f64,
    pub start_param: f64,
    pub end_param: f64,
}

impl Default for EllipseEntity {
    fn default() -> Self {
        Self {
            center: Point3::ZERO,
            major_axis: Vec3::X_AXIS,
            extrusion: Vec3::Z_AXIS,
            minor_ratio: 0.5,
            start_param: 0.0,
            end_param: std::f64::consts::TAU,
        }
    }
}

/// Semi-infinite `RAY` entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RayEntity {
    pub base_point: Point3,
    pub direction: Vec3,
}

impl Default for RayEntity {
    fn default() -> Self {
        Self {
            base_point: Point3::ZERO,
            direction: Vec3::X_AXIS,
        }
    }
}

/// Doubly-infinite construction line (`XLINE`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XLineEntity {
    pub base_point: Point3,
    pub direction: Vec3,
}

impl Default for XLineEntity {
    fn default() -> Self {
        Self {
            base_point: Point3::ZERO,
            direction: Vec3::X_AXIS,
        }
    }
}

/// 2D filled triangle/quad (`SOLID`). Corners in OCS.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SolidEntity {
    pub corners: [Point2; 4],
    pub elevation: f64,
    pub thickness: f64,
    pub extrusion: Vec3,
}

impl Default for SolidEntity {
    fn default() -> Self {
        Self {
            corners: [Point2::ZERO; 4],
            elevation: 0.0,
            thickness: 0.0,
            extrusion: Vec3::Z_AXIS,
        }
    }
}

/// 2D solid `TRACE` quad. Corners in OCS.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TraceEntity {
    pub corners: [Point2; 4],
    pub elevation: f64,
    pub thickness: f64,
    pub extrusion: Vec3,
}

impl Default for TraceEntity {
    fn default() -> Self {
        Self {
            corners: [Point2::ZERO; 4],
            elevation: 0.0,
            thickness: 0.0,
            extrusion: Vec3::Z_AXIS,
        }
    }
}

/// 3D planar triangular or quadrilateral face (`3DFACE`) in WCS.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Face3DEntity {
    pub corners: [Point3; 4],
    /// Bitmask of invisible edges: bits `0..=3` correspond to edges 1..4.
    pub invisible_edges: u8,
}

impl Default for Face3DEntity {
    fn default() -> Self {
        Self {
            corners: [Point3::ZERO; 4],
            invisible_edges: 0,
        }
    }
}

/// Vertex within an `LWPOLYLINE`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct LwVertex {
    pub x: f64,
    pub y: f64,
    pub start_width: f64,
    pub end_width: f64,
    pub bulge: f64,
    pub id: i32,
}

impl LwVertex {
    pub const fn new(x: f64, y: f64) -> Self {
        Self {
            x,
            y,
            start_width: 0.0,
            end_width: 0.0,
            bulge: 0.0,
            id: 0,
        }
    }

    pub const fn with_bulge(x: f64, y: f64, bulge: f64) -> Self {
        Self {
            x,
            y,
            start_width: 0.0,
            end_width: 0.0,
            bulge,
            id: 0,
        }
    }
}

/// Lightweight 2D polyline (`LWPOLYLINE`, R14+) in OCS.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LwPolylineEntity {
    /// Flags (`1`=closed, `128`=plinegen).
    pub flags: u16,
    pub constant_width: Option<f64>,
    pub elevation: f64,
    pub thickness: f64,
    pub extrusion: Vec3,
    pub vertices: Vec<LwVertex>,
}

impl Default for LwPolylineEntity {
    fn default() -> Self {
        Self {
            flags: 0,
            constant_width: None,
            elevation: 0.0,
            thickness: 0.0,
            extrusion: Vec3::Z_AXIS,
            vertices: Vec::new(),
        }
    }
}

impl LwPolylineEntity {
    pub const fn is_closed(&self) -> bool {
        (self.flags & 1) != 0
    }

    pub fn set_closed(&mut self, closed: bool) {
        if closed {
            self.flags |= 1;
        } else {
            self.flags &= !1;
        }
    }
}

/// 2D polyline vertex (`VERTEX` owned by `Polyline2D`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PolylineVertex2D {
    pub handle: Handle,
    pub position: Point3,
    pub start_width: f64,
    pub end_width: f64,
    pub bulge: f64,
    pub flags: u8,
    pub tangent_dir: f64,
    pub id: i32,
}

/// Classic 2D heavy `POLYLINE` (OCS).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Polyline2DEntity {
    pub flags: u16,
    pub curve_smooth_type: u16,
    pub default_start_width: f64,
    pub default_end_width: f64,
    pub elevation: f64,
    pub thickness: f64,
    pub extrusion: Vec3,
    pub vertices: Vec<PolylineVertex2D>,
    pub seqend_handle: Handle,
}

impl Default for Polyline2DEntity {
    fn default() -> Self {
        Self {
            flags: 0,
            curve_smooth_type: 0,
            default_start_width: 0.0,
            default_end_width: 0.0,
            elevation: 0.0,
            thickness: 0.0,
            extrusion: Vec3::Z_AXIS,
            vertices: Vec::new(),
            seqend_handle: Handle::NULL,
        }
    }
}

impl Polyline2DEntity {
    pub const fn is_closed(&self) -> bool {
        (self.flags & 1) != 0
    }
}

/// 3D `POLYLINE` (WCS).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Polyline3DEntity {
    pub flags: u16,
    pub curve_smooth_type: u16,
    pub vertices: Vec<Point3>,
    pub vertex_handles: Vec<Handle>,
    pub seqend_handle: Handle,
}

impl Polyline3DEntity {
    pub const fn is_closed(&self) -> bool {
        (self.flags & 1) != 0
    }
}

/// M x N polygon mesh `POLYLINE`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PolygonMeshEntity {
    pub flags: u16,
    pub m_count: u16,
    pub n_count: u16,
    pub m_smooth_density: u16,
    pub n_smooth_density: u16,
    pub smooth_type: u16,
    pub vertices: Vec<Point3>,
    pub vertex_handles: Vec<Handle>,
    pub seqend_handle: Handle,
}

/// Single face index record inside a [`PolyfaceMeshEntity`].
///
/// 1-based vertex indices; negative indices indicate invisible edges (DXF groups 71..74).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PolyfaceFace {
    pub handle: Handle,
    pub indices: [i32; 4],
    pub color: Option<Color>,
    pub layer: Option<String>,
}

/// Polyface mesh `POLYLINE`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PolyfaceMeshEntity {
    pub flags: u16,
    pub vertices: Vec<Point3>,
    pub faces: Vec<PolyfaceFace>,
    pub vertex_handles: Vec<Handle>,
    pub seqend_handle: Handle,
}

/// NURBS `SPLINE` entity in WCS.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SplineEntity {
    pub degree: i32,
    /// DXF group 70 flags (`1`=closed, `2`=periodic, `4`=rational, `8`=planar, `16`=linear).
    pub flags: i32,
    pub knot_tolerance: f64,
    pub control_tolerance: f64,
    pub fit_tolerance: f64,
    pub normal: Vec3,
    pub start_tangent: Option<Vec3>,
    pub end_tangent: Option<Vec3>,
    pub knots: Vec<f64>,
    pub control_points: Vec<Point3>,
    pub weights: Vec<f64>,
    pub fit_points: Vec<Point3>,
    /// R2013+ spline method (`1` = fit points, `2` = control vertices).
    pub spline_method: u8,
    pub knot_parameterization: u8,
}

impl Default for SplineEntity {
    fn default() -> Self {
        Self {
            degree: 3,
            flags: 8,
            knot_tolerance: 1e-7,
            control_tolerance: 1e-7,
            fit_tolerance: 1e-7,
            normal: Vec3::Z_AXIS,
            start_tangent: None,
            end_tangent: None,
            knots: Vec::new(),
            control_points: Vec::new(),
            weights: Vec::new(),
            fit_points: Vec::new(),
            spline_method: 2,
            knot_parameterization: 0,
        }
    }
}

impl SplineEntity {
    pub const fn is_closed(&self) -> bool {
        (self.flags & 1) != 0
    }
    pub const fn is_periodic(&self) -> bool {
        (self.flags & 2) != 0
    }
    pub fn is_rational(&self) -> bool {
        (self.flags & 4) != 0 || !self.weights.is_empty()
    }
}

/// Single-line `TEXT` entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextEntity {
    pub insertion_point: Point3,
    pub alignment_point: Option<Point3>,
    pub height: f64,
    pub value: String,
    pub rotation: f64,
    pub oblique_angle: f64,
    pub width_factor: f64,
    pub thickness: f64,
    pub extrusion: Vec3,
    pub generation_flags: u16,
    pub h_align: i16,
    pub v_align: i16,
    pub style_name: String,
    pub style_handle: Handle,
}

impl Default for TextEntity {
    fn default() -> Self {
        Self {
            insertion_point: Point3::ZERO,
            alignment_point: None,
            height: 2.5,
            value: String::new(),
            rotation: 0.0,
            oblique_angle: 0.0,
            width_factor: 1.0,
            thickness: 0.0,
            extrusion: Vec3::Z_AXIS,
            generation_flags: 0,
            h_align: 0,
            v_align: 0,
            style_name: "STANDARD".to_string(),
            style_handle: Handle::NULL,
        }
    }
}

/// Multiline formatted `MTEXT` entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MTextEntity {
    pub insertion_point: Point3,
    pub extrusion: Vec3,
    pub x_axis_dir: Vec3,
    pub text_height: f64,
    pub rect_width: f64,
    pub rect_height: f64,
    /// Attachment point (`1..=9`: TopLeft..BottomRight).
    pub attachment_point: i16,
    /// Drawing direction (`1`=LtoR, `3`=TopToBottom, `5`=ByStyle).
    pub drawing_direction: i16,
    pub line_spacing_style: i16,
    pub line_spacing_factor: f64,
    pub value: String,
    pub style_name: String,
    pub style_handle: Handle,
    pub background_fill: i32,
    pub background_color: Option<Color>,
    pub background_scale: f64,
    pub background_transparency: i32,
    pub column_type: i16,
    pub column_count: i16,
    pub column_flow_reversed: bool,
    pub column_auto_height: bool,
    pub column_width: f64,
    pub column_gutter: f64,
    pub column_heights: Vec<f64>,
}

impl Default for MTextEntity {
    fn default() -> Self {
        Self {
            insertion_point: Point3::ZERO,
            extrusion: Vec3::Z_AXIS,
            x_axis_dir: Vec3::X_AXIS,
            text_height: 2.5,
            rect_width: 0.0,
            rect_height: 0.0,
            attachment_point: 1,
            drawing_direction: 1,
            line_spacing_style: 1,
            line_spacing_factor: 1.0,
            value: String::new(),
            style_name: "STANDARD".to_string(),
            style_handle: Handle::NULL,
            background_fill: 0,
            background_color: None,
            background_scale: 1.5,
            background_transparency: 0,
            column_type: 0,
            column_count: 0,
            column_flow_reversed: false,
            column_auto_height: true,
            column_width: 0.0,
            column_gutter: 0.0,
            column_heights: Vec::new(),
        }
    }
}

/// Shared fields between `ATTRIB` and `ATTDEF`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttributeCommon {
    pub handle: Handle,
    pub insertion_point: Point3,
    pub alignment_point: Option<Point3>,
    pub height: f64,
    pub value: String,
    pub tag: String,
    /// Flags (`1`=invisible, `2`=constant, `4`=verify, `8`=preset).
    pub flags: u8,
    pub field_length: i16,
    pub rotation: f64,
    pub oblique_angle: f64,
    pub width_factor: f64,
    pub thickness: f64,
    pub extrusion: Vec3,
    pub generation_flags: u16,
    pub h_align: i16,
    pub v_align: i16,
    pub style_name: String,
    pub style_handle: Handle,
    pub lock_position: bool,
    pub mtext: Option<Box<MTextEntity>>,
}

impl Default for AttributeCommon {
    fn default() -> Self {
        Self {
            handle: Handle::NULL,
            insertion_point: Point3::ZERO,
            alignment_point: None,
            height: 2.5,
            value: String::new(),
            tag: String::new(),
            flags: 0,
            field_length: 0,
            rotation: 0.0,
            oblique_angle: 0.0,
            width_factor: 1.0,
            thickness: 0.0,
            extrusion: Vec3::Z_AXIS,
            generation_flags: 0,
            h_align: 0,
            v_align: 0,
            style_name: "STANDARD".to_string(),
            style_handle: Handle::NULL,
            lock_position: false,
            mtext: None,
        }
    }
}

/// Block attribute instance (`ATTRIB`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AttribEntity {
    pub common: EntityCommon,
    pub attr: AttributeCommon,
}

/// Block attribute definition (`ATTDEF`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AttdefEntity {
    pub attr: AttributeCommon,
    pub prompt: String,
    pub version: u8,
}

/// Block reference (`INSERT` or `MINSERT`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InsertEntity {
    pub block_name: String,
    pub block_handle: Handle,
    pub position: Point3,
    pub scale: Vec3,
    pub rotation: f64,
    pub extrusion: Vec3,
    pub columns: u16,
    pub rows: u16,
    pub column_spacing: f64,
    pub row_spacing: f64,
    pub attribs: Vec<AttribEntity>,
    pub seqend_handle: Handle,
}

impl Default for InsertEntity {
    fn default() -> Self {
        Self {
            block_name: String::new(),
            block_handle: Handle::NULL,
            position: Point3::ZERO,
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            extrusion: Vec3::Z_AXIS,
            columns: 1,
            rows: 1,
            column_spacing: 0.0,
            row_spacing: 0.0,
            attribs: Vec::new(),
            seqend_handle: Handle::NULL,
        }
    }
}

/// Single polyline vertex inside a [`HatchBoundaryLoop`].
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct HatchPolyVertex {
    pub x: f64,
    pub y: f64,
    pub bulge: f64,
}

/// Boundary edge inside a non-polyline [`HatchBoundaryLoop`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum HatchEdge {
    Line {
        start: Point2,
        end: Point2,
    },
    Arc {
        center: Point2,
        radius: f64,
        start_angle: f64,
        end_angle: f64,
        ccw: bool,
    },
    Ellipse {
        center: Point2,
        major_axis: Point2,
        minor_ratio: f64,
        start_angle: f64,
        end_angle: f64,
        ccw: bool,
    },
    Spline {
        degree: i32,
        rational: bool,
        periodic: bool,
        knots: Vec<f64>,
        control_points: Vec<Point2>,
        weights: Vec<f64>,
        fit_points: Vec<Point2>,
        start_tangent: Option<Point2>,
        end_tangent: Option<Point2>,
    },
}

/// Closed boundary path defining an outer island or hole of a [`HatchEntity`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HatchBoundaryLoop {
    /// Boundary path flags (bit `1`=external, `2`=polyline, `4`=derived, `8`=textbox, `16`=outermost).
    pub flags: i32,
    pub polyline_closed: bool,
    pub polyline_vertices: Vec<HatchPolyVertex>,
    pub edges: Vec<HatchEdge>,
    pub source_handles: Vec<Handle>,
}

impl Default for HatchBoundaryLoop {
    fn default() -> Self {
        Self {
            flags: 1,
            polyline_closed: true,
            polyline_vertices: Vec::new(),
            edges: Vec::new(),
            source_handles: Vec::new(),
        }
    }
}

/// Pattern line definition inside a non-solid [`HatchEntity`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct HatchPatternLine {
    pub angle: f64,
    pub base_point: Point2,
    pub offset: Point2,
    pub dashes: Vec<f64>,
}

/// Gradient fill specification (`HATCH`, R2004+).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HatchGradient {
    pub is_gradient: bool,
    pub reserved: u32,
    pub angle: f64,
    pub shift: f64,
    pub is_single_color: bool,
    pub tint: f64,
    pub colors: Vec<(f64, Color)>,
    pub name: String,
}

impl Default for HatchGradient {
    fn default() -> Self {
        Self {
            is_gradient: false,
            reserved: 0,
            angle: 0.0,
            shift: 0.0,
            is_single_color: false,
            tint: 1.0,
            colors: Vec::new(),
            name: "LINEAR".to_string(),
        }
    }
}

/// Filled region or pattern (`HATCH`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HatchEntity {
    pub elevation: f64,
    pub extrusion: Vec3,
    pub pattern_name: String,
    pub is_solid: bool,
    pub associative: bool,
    /// `0`=Normal, `1`=Outer, `2`=Ignore.
    pub hatch_style: i16,
    /// `0`=User-defined, `1`=Predefined, `2`=Custom.
    pub pattern_type: i16,
    pub pattern_angle: f64,
    pub pattern_scale: f64,
    pub double_hatch: bool,
    pub pixel_size: f64,
    pub gradient: Option<HatchGradient>,
    pub loops: Vec<HatchBoundaryLoop>,
    pub pattern_lines: Vec<HatchPatternLine>,
    pub seed_points: Vec<Point2>,
    /// DWG `MPOLYGON` vs standard `HATCH`.
    pub is_mpolygon: bool,
}

impl Default for HatchEntity {
    fn default() -> Self {
        Self {
            elevation: 0.0,
            extrusion: Vec3::Z_AXIS,
            pattern_name: "SOLID".to_string(),
            is_solid: true,
            associative: false,
            hatch_style: 0,
            pattern_type: 1,
            pattern_angle: 0.0,
            pattern_scale: 1.0,
            double_hatch: false,
            pixel_size: 0.0,
            gradient: None,
            loops: Vec::new(),
            pattern_lines: Vec::new(),
            seed_points: Vec::new(),
            is_mpolygon: false,
        }
    }
}

/// Fields common to all `DIMENSION` sub-types.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DimensionCommon {
    pub version: u8,
    pub block_name: String,
    pub block_handle: Handle,
    pub definition_point: Point3,
    pub text_midpoint: Point3,
    pub insertion_point: Point3,
    pub dim_type_flags: u8,
    pub attachment_point: i16,
    pub line_spacing_style: i16,
    pub line_spacing_factor: f64,
    pub actual_measurement: f64,
    pub user_text: String,
    pub text_rotation: f64,
    pub horizontal_direction: f64,
    pub extrusion: Vec3,
    pub style_name: String,
    pub style_handle: Handle,
    pub insertion_scale: Vec3,
    pub flip_arrow1: bool,
    pub flip_arrow2: bool,
    pub dim_line_rotation: f64,
}

impl Default for DimensionCommon {
    fn default() -> Self {
        Self {
            version: 0,
            block_name: String::new(),
            block_handle: Handle::NULL,
            definition_point: Point3::ZERO,
            text_midpoint: Point3::ZERO,
            insertion_point: Point3::ZERO,
            dim_type_flags: 0,
            attachment_point: 5,
            line_spacing_style: 1,
            line_spacing_factor: 1.0,
            actual_measurement: 0.0,
            user_text: String::new(),
            text_rotation: 0.0,
            horizontal_direction: 0.0,
            extrusion: Vec3::Z_AXIS,
            style_name: "STANDARD".to_string(),
            style_handle: Handle::NULL,
            insertion_scale: Vec3::new(1.0, 1.0, 1.0),
            flip_arrow1: false,
            flip_arrow2: false,
            dim_line_rotation: 0.0,
        }
    }
}

/// Dimension variant-specific points & angles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DimensionKind {
    Rotated {
        ext_line1_start: Point3,
        ext_line2_start: Point3,
        rotation_angle: f64,
        oblique_angle: f64,
    },
    Aligned {
        ext_line1_start: Point3,
        ext_line2_start: Point3,
        oblique_angle: f64,
    },
    Angular2Line {
        line1_start: Point3,
        line1_end: Point3,
        line2_start: Point3,
        arc_point: Point3,
    },
    Angular3Point {
        ext_line1_start: Point3,
        ext_line2_start: Point3,
        vertex_point: Point3,
    },
    Diameter {
        chord_point: Point3,
        leader_length: f64,
    },
    Radius {
        chord_point: Point3,
        leader_length: f64,
    },
    Ordinate {
        feature_location: Point3,
        leader_endpoint: Point3,
        is_x_type: bool,
    },
    ArcLength {
        ext_line1_start: Point3,
        ext_line2_start: Point3,
        arc_point: Point3,
    },
}

/// Unified `DIMENSION` entity supporting linear, aligned, angular, radial, diameter, ordinate, and arc dimensions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DimensionEntity {
    pub common: DimensionCommon,
    pub kind: DimensionKind,
}

/// Classic `LEADER` annotation entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LeaderEntity {
    pub style_name: String,
    pub style_handle: Handle,
    pub has_arrowhead: bool,
    pub path_type: i16,
    pub annotation_type: i16,
    pub hookline_direction: i16,
    pub has_hookline: bool,
    pub text_height: f64,
    pub text_width: f64,
    pub vertices: Vec<Point3>,
    pub annotation_handle: Handle,
    pub extrusion: Vec3,
    pub x_axis_dir: Vec3,
    pub offset_to_block_ins: Vec3,
    pub offset_to_annotation: Vec3,
    pub end_tangent: Option<Vec3>,
    pub dimgap: f64,
}

impl Default for LeaderEntity {
    fn default() -> Self {
        Self {
            style_name: "STANDARD".to_string(),
            style_handle: Handle::NULL,
            has_arrowhead: true,
            path_type: 0,
            annotation_type: 3,
            hookline_direction: 0,
            has_hookline: false,
            text_height: 2.5,
            text_width: 0.0,
            vertices: Vec::new(),
            annotation_handle: Handle::NULL,
            extrusion: Vec3::Z_AXIS,
            x_axis_dir: Vec3::X_AXIS,
            offset_to_block_ins: Vec3::new(0.0, 0.0, 0.0),
            offset_to_annotation: Vec3::new(0.0, 0.0, 0.0),
            end_tangent: None,
            dimgap: 0.09,
        }
    }
}

/// Single leader line inside an [`MLeaderBranch`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MLeaderLine {
    pub vertices: Vec<Point3>,
    pub line_index: i32,
}

/// Leader branch (dogleg + leader lines) inside an [`MLeaderEntity`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MLeaderBranch {
    pub has_last_leader_line: bool,
    pub has_dogleg_vector: bool,
    pub last_leader_line_point: Point3,
    pub dogleg_vector: Vec3,
    pub dogleg_length: f64,
    pub leader_index: i32,
    pub lines: Vec<MLeaderLine>,
}

/// `MULTILEADER` text content payload.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MLeaderText {
    pub text: String,
    pub direction: Vec3,
    pub location: Point3,
    pub rotation: f64,
    pub width: f64,
    pub height: f64,
    pub line_spacing_factor: f64,
    pub line_spacing_style: i16,
    pub color: Color,
    pub alignment: i16,
    pub flow_direction: i16,
    pub style_handle: Handle,
}

/// `MULTILEADER` block content payload.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MLeaderBlock {
    pub block_handle: Handle,
    pub normal: Vec3,
    pub location: Point3,
    pub scale: Vec3,
    pub rotation: f64,
    pub color: Color,
}

/// `MULTILEADER` entity (`R2000+` / `R2007+`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MLeaderEntity {
    pub class_version: i16,
    pub style_handle: Handle,
    pub content_type: i16,
    pub leader_type: i16,
    pub line_color: Color,
    pub linetype_handle: Handle,
    pub lineweight: LineWeight,
    pub has_landing: bool,
    pub has_dogleg: bool,
    pub dogleg_length: f64,
    pub arrow_head_handle: Handle,
    pub arrow_size: f64,
    pub scale: f64,
    pub label_position: Point3,
    pub normal: Vec3,
    pub x_axis_dir: Vec3,
    pub base_point: Point3,
    pub mtext: Option<MLeaderText>,
    pub block: Option<MLeaderBlock>,
    pub branches: Vec<MLeaderBranch>,
}

impl Default for MLeaderEntity {
    fn default() -> Self {
        Self {
            class_version: 2,
            style_handle: Handle::NULL,
            content_type: 2,
            leader_type: 1,
            line_color: Color::ByBlock,
            linetype_handle: Handle::NULL,
            lineweight: LineWeight::ByBlock,
            has_landing: true,
            has_dogleg: true,
            dogleg_length: 8.0,
            arrow_head_handle: Handle::NULL,
            arrow_size: 2.5,
            scale: 1.0,
            label_position: Point3::ZERO,
            normal: Vec3::Z_AXIS,
            x_axis_dir: Vec3::X_AXIS,
            base_point: Point3::ZERO,
            mtext: None,
            block: None,
            branches: Vec::new(),
        }
    }
}

/// Geometric GD&T `TOLERANCE` frame entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToleranceEntity {
    pub style_name: String,
    pub style_handle: Handle,
    pub insertion_point: Point3,
    pub x_axis_dir: Vec3,
    pub extrusion: Vec3,
    pub text: String,
}

impl Default for ToleranceEntity {
    fn default() -> Self {
        Self {
            style_name: "STANDARD".to_string(),
            style_handle: Handle::NULL,
            insertion_point: Point3::ZERO,
            x_axis_dir: Vec3::X_AXIS,
            extrusion: Vec3::Z_AXIS,
            text: String::new(),
        }
    }
}

/// Vertex in a multi-line [`MLineEntity`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MLineVertex {
    pub position: Point3,
    pub direction: Vec3,
    pub miter_direction: Vec3,
    pub element_params: Vec<Vec<f64>>,
    pub element_area_fills: Vec<Vec<f64>>,
}

/// Parallel multi-line `MLINE` entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MLineEntity {
    pub style_name: String,
    pub style_handle: Handle,
    pub scale: f64,
    pub justification: u8,
    pub flags: u16,
    pub extrusion: Vec3,
    pub start_point: Point3,
    pub num_lines_in_style: u8,
    pub vertices: Vec<MLineVertex>,
}

impl Default for MLineEntity {
    fn default() -> Self {
        Self {
            style_name: "STANDARD".to_string(),
            style_handle: Handle::NULL,
            scale: 1.0,
            justification: 0,
            flags: 0,
            extrusion: Vec3::Z_AXIS,
            start_point: Point3::ZERO,
            num_lines_in_style: 2,
            vertices: Vec::new(),
        }
    }
}

/// Paper space floating `VIEWPORT` entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViewportEntity {
    pub center: Point3,
    pub width: f64,
    pub height: f64,
    pub status: i16,
    pub id: i16,
    pub view_center: Point2,
    pub snap_base: Point2,
    pub snap_spacing: Point2,
    pub grid_spacing: Point2,
    pub view_dir: Vec3,
    pub view_target: Point3,
    pub lens_length: f64,
    pub front_clip: f64,
    pub back_clip: f64,
    pub view_height: f64,
    pub snap_angle: f64,
    pub twist_angle: f64,
    pub circle_zoom: i16,
    pub flags: u32,
    pub plotstyle_sheet: String,
    pub render_mode: u8,
    pub ucs_per_viewport: bool,
    pub ucs_origin: Point3,
    pub ucs_xdir: Vec3,
    pub ucs_ydir: Vec3,
    pub ucs_ortho_type: i16,
    pub ucs_elevation: f64,
    pub ucs_handle: Handle,
    pub ucs_base_handle: Handle,
    pub clip_boundary_handle: Handle,
    pub frozen_layers: Vec<Handle>,
    pub background_handle: Handle,
    pub visualstyle_handle: Handle,
    pub sun_handle: Handle,
    pub shade_plot_mode: i16,
    pub default_lighting: bool,
    pub default_lighting_type: u8,
    pub brightness: f64,
    pub contrast: f64,
    pub ambient_color: Color,
}

impl Default for ViewportEntity {
    fn default() -> Self {
        Self {
            center: Point3::ZERO,
            width: 10.0,
            height: 8.0,
            status: 1,
            id: 2,
            view_center: Point2::ZERO,
            snap_base: Point2::ZERO,
            snap_spacing: Point2::new(0.5, 0.5),
            grid_spacing: Point2::new(0.5, 0.5),
            view_dir: Vec3::Z_AXIS,
            view_target: Point3::ZERO,
            lens_length: 50.0,
            front_clip: 0.0,
            back_clip: 0.0,
            view_height: 10.0,
            snap_angle: 0.0,
            twist_angle: 0.0,
            circle_zoom: 1000,
            flags: 0,
            plotstyle_sheet: String::new(),
            render_mode: 0,
            ucs_per_viewport: false,
            ucs_origin: Point3::ZERO,
            ucs_xdir: Vec3::X_AXIS,
            ucs_ydir: Vec3::Y_AXIS,
            ucs_ortho_type: 0,
            ucs_elevation: 0.0,
            ucs_handle: Handle::NULL,
            ucs_base_handle: Handle::NULL,
            clip_boundary_handle: Handle::NULL,
            frozen_layers: Vec::new(),
            background_handle: Handle::NULL,
            visualstyle_handle: Handle::NULL,
            sun_handle: Handle::NULL,
            shade_plot_mode: 0,
            default_lighting: true,
            default_lighting_type: 1,
            brightness: 0.0,
            contrast: 0.0,
            ambient_color: Color::Index(0),
        }
    }
}

/// Raster `IMAGE` or `WIPEOUT` entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RasterImageEntity {
    pub class_version: i32,
    pub insertion_point: Point3,
    pub u_vector: Vec3,
    pub v_vector: Vec3,
    pub image_size: Point2,
    pub image_def_handle: Handle,
    pub display_flags: u16,
    pub clipping_enabled: bool,
    pub brightness: i8,
    pub contrast: i8,
    pub fade: i8,
    pub reactor_handle: Handle,
    /// `1` = rectangular, `2` = polygonal.
    pub clip_boundary_type: i16,
    pub clip_vertices: Vec<Point2>,
}

impl Default for RasterImageEntity {
    fn default() -> Self {
        Self {
            class_version: 0,
            insertion_point: Point3::ZERO,
            u_vector: Vec3::X_AXIS,
            v_vector: Vec3::Y_AXIS,
            image_size: Point2::new(1.0, 1.0),
            image_def_handle: Handle::NULL,
            display_flags: 7,
            clipping_enabled: false,
            brightness: 50,
            contrast: 50,
            fade: 0,
            reactor_handle: Handle::NULL,
            clip_boundary_type: 1,
            clip_vertices: Vec::new(),
        }
    }
}

/// Cell within an `ACAD_TABLE` entity.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TableCell {
    pub row: usize,
    pub col: usize,
    pub cell_type: i16,
    pub edge_flags: i32,
    pub merged: bool,
    pub text: String,
    pub block_handle: Handle,
    pub text_style_handle: Handle,
    pub text_height: Option<f64>,
    pub rotation: f64,
    pub background_color: Option<Color>,
    pub content_color: Option<Color>,
    pub alignment: Option<i16>,
}

/// `ACAD_TABLE` entity (`R2004+`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableEntity {
    pub insertion_point: Point3,
    pub direction: Vec3,
    pub normal: Vec3,
    pub table_style_handle: Handle,
    pub block_handle: Handle,
    pub flow_direction: i16,
    pub num_rows: usize,
    pub num_cols: usize,
    pub row_heights: Vec<f64>,
    pub col_widths: Vec<f64>,
    pub cells: Vec<TableCell>,
}

impl Default for TableEntity {
    fn default() -> Self {
        Self {
            insertion_point: Point3::ZERO,
            direction: Vec3::X_AXIS,
            normal: Vec3::Z_AXIS,
            table_style_handle: Handle::NULL,
            block_handle: Handle::NULL,
            flow_direction: 0,
            num_rows: 0,
            num_cols: 0,
            row_heights: Vec::new(),
            col_widths: Vec::new(),
            cells: Vec::new(),
        }
    }
}

/// `SHAPE` entity referencing an SHX symbol.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapeEntity {
    pub position: Point3,
    pub size: f64,
    pub name: String,
    pub style_handle: Handle,
    pub rotation: f64,
    pub width_factor: f64,
    pub oblique_angle: f64,
    pub thickness: f64,
    pub extrusion: Vec3,
}

impl Default for ShapeEntity {
    fn default() -> Self {
        Self {
            position: Point3::ZERO,
            size: 1.0,
            name: String::new(),
            style_handle: Handle::NULL,
            rotation: 0.0,
            width_factor: 1.0,
            oblique_angle: 0.0,
            thickness: 0.0,
            extrusion: Vec3::Z_AXIS,
        }
    }
}

/// Subdivision `MESH` entity (`R2010+`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SubDMeshEntity {
    pub version: i16,
    pub blend_crease: bool,
    pub subdivision_levels: i32,
    pub vertices: Vec<Point3>,
    pub faces: Vec<Vec<u32>>,
    pub edges: Vec<(u32, u32, Option<f64>)>,
}

/// Embedded `OLE2FRAME` object.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Ole2FrameEntity {
    pub version: u16,
    pub mode: u16,
    pub lock_aspect: u8,
    pub upper_left: Point3,
    pub lower_right: Point3,
    pub type_flag: i32,
    pub app_name: String,
    pub binary_data: Vec<u8>,
}

/// Underlay media type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum UnderlayKind {
    #[default]
    Pdf,
    Dwf,
    Dgn,
}

/// Underlay reference (`PDFUNDERLAY`, `DWFUNDERLAY`, `DGNUNDERLAY`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnderlayEntity {
    pub kind: UnderlayKind,
    pub insertion_point: Point3,
    pub scale: Vec3,
    pub rotation: f64,
    pub extrusion: Vec3,
    pub definition_handle: Handle,
    pub flags: u8,
    pub contrast: u8,
    pub fade: u8,
    pub clip_boundary: Vec<Point2>,
}

impl Default for UnderlayEntity {
    fn default() -> Self {
        Self {
            kind: UnderlayKind::Pdf,
            insertion_point: Point3::ZERO,
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            extrusion: Vec3::Z_AXIS,
            definition_handle: Handle::NULL,
            flags: 2,
            contrast: 100,
            fade: 0,
            clip_boundary: Vec::new(),
        }
    }
}

/// Losslessly preserved proxy or custom-class entity (`ACAD_PROXY_ENTITY`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ProxyEntityData {
    pub class_id: u16,
    pub dxf_name: String,
    pub cpp_class_name: String,
    pub app_class_id: u32,
    pub orig_data_format_is_dxf: bool,
    pub raw_dwg_bits: Option<Vec<u8>>,
    pub raw_dwg_bit_size: u32,
    pub raw_dxf_pairs: Vec<(i32, String)>,
    pub references: Vec<Handle>,
}
