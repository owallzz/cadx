//! DWG graphical entity codecs (fixed IDs `0x01..=0x4A`, `0x1F2` proxy, and class-dispatched `>= 500`).

use crate::bitstream::{read_str_from, write_str_to, BitWriter};
use crate::objects_common::{read_entity_common, write_entity_common, ParsedObjectFrame};
use crust_core::codepage::CodePage;
use crust_core::entities::*;
use crust_core::error::Result;
use crust_core::handle::Handle;
use crust_core::math::{Point2, Point3, Vec3};
use crust_core::style::Color;
use crust_core::version::CadVersion;
use crust_core::xdata::{AcisEntityData, AcisFormat};
use crust_core::Document;

/// Intermediate parsed compound/structural DWG record used by the high-level assembler.
pub enum ParsedDwgItem {
    Entity(Box<Entity>),
    BlockBegin {
        handle: Handle,
        owner: Handle,
        name: String,
    },
    Endblk {
        handle: Handle,
        owner: Handle,
    },
    Seqend {
        handle: Handle,
        owner: Handle,
    },
    Vertex2D {
        owner: Handle,
        vertex: PolylineVertex2D,
    },
    Vertex3D {
        owner: Handle,
        handle: Handle,
        position: Point3,
    },
    VertexFace {
        owner: Handle,
        face: PolyfaceFace,
    },
}

/// Returns `true` if `obj_type` denotes a graphical entity object.
pub fn is_entity_type(ot: u16, doc: &Document) -> bool {
    matches!(
        ot,
        0x01..=0x08
            | 0x0A..=0x29
            | 0x2C..=0x2F
            | 0x4A
            | 0x1F2
    ) || doc
        .classes
        .get_by_number(ot)
        .is_some_and(|c| c.is_entity_class())
}

/// Decodes a DWG graphical entity or compound sub-entity (`BLOCK`/`ENDBLK`/`VERTEX`/`SEQEND`).
pub fn read_dwg_entity(
    frame: &mut ParsedObjectFrame<'_>,
    doc: &Document,
) -> Result<ParsedDwgItem> {
    let ver = frame.main.version;
    let ot = frame.obj_type;
    let dxf_name = doc
        .classes
        .get_by_number(ot)
        .map(|c| c.dxf_name.to_ascii_uppercase())
        .unwrap_or_default();

    let (common, _) = read_entity_common(frame)?;
    let obj_h = common.handle;
    let owner_h = common.owner_handle;

    // Compound markers & sub-entities
    match ot {
        0x04 => {
            let name = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
            return Ok(ParsedDwgItem::BlockBegin {
                handle: obj_h,
                owner: owner_h,
                name,
            });
        }
        0x05 => {
            return Ok(ParsedDwgItem::Endblk {
                handle: obj_h,
                owner: owner_h,
            });
        }
        0x06 => {
            return Ok(ParsedDwgItem::Seqend {
                handle: obj_h,
                owner: owner_h,
            });
        }
        0x0A => {
            let flags = frame.main.read_rc()?;
            let position = frame.main.read_3bd()?;
            let sw = frame.main.read_bd()?;
            let ew = frame.main.read_bd()?;
            let bulge = frame.main.read_bd()?;
            let id = if ver >= CadVersion::R2010 { frame.main.read_bl()? } else { 0 };
            let tangent_dir = frame.main.read_bd()?;
            return Ok(ParsedDwgItem::Vertex2D {
                owner: owner_h,
                vertex: PolylineVertex2D {
                    handle: obj_h,
                    position,
                    start_width: sw,
                    end_width: ew,
                    bulge,
                    flags,
                    tangent_dir,
                    id,
                },
            });
        }
        0x0B..=0x0D => {
            let _flags = frame.main.read_rc()?;
            let position = frame.main.read_3bd()?;
            return Ok(ParsedDwgItem::Vertex3D {
                owner: owner_h,
                handle: obj_h,
                position,
            });
        }
        0x0E => {
            let i1 = frame.main.read_bs()? as i32;
            let i2 = frame.main.read_bs()? as i32;
            let i3 = frame.main.read_bs()? as i32;
            let i4 = frame.main.read_bs()? as i32;
            return Ok(ParsedDwgItem::VertexFace {
                owner: owner_h,
                face: PolyfaceFace {
                    handle: obj_h,
                    indices: [i1, i2, i3, i4],
                    color: None,
                    layer: None,
                },
            });
        }
        _ => {}
    }

    let kind = if ot == 0x1F2 {
        EntityKind::ProxyEntity(read_proxy_entity(frame, "ACAD_PROXY_ENTITY")?)
    } else if ot >= 500 {
        match dxf_name.as_str() {
            "LWPOLYLINE" => EntityKind::LwPolyline(read_lwpolyline(frame)?),
            "HATCH" | "MPOLYGON" => EntityKind::Hatch(read_hatch(frame, dxf_name == "MPOLYGON")?),
            "IMAGE" | "WIPEOUT" => {
                let r = read_raster(frame)?;
                if dxf_name == "WIPEOUT" {
                    EntityKind::Wipeout(r)
                } else {
                    EntityKind::Image(r)
                }
            }
            "ACAD_TABLE" => EntityKind::Table(read_table(frame)?),
            "MULTILEADER" | "MLEADER" => EntityKind::MLeader(read_mleader(frame)?),
            "MESH" => EntityKind::Mesh(read_mesh(frame)?),
            "PDFUNDERLAY" => EntityKind::Underlay(read_underlay(frame, UnderlayKind::Pdf)?),
            "DWFUNDERLAY" => EntityKind::Underlay(read_underlay(frame, UnderlayKind::Dwf)?),
            "DGNUNDERLAY" => EntityKind::Underlay(read_underlay(frame, UnderlayKind::Dgn)?),
            _ => EntityKind::ProxyEntity(read_proxy_entity(frame, &dxf_name)?),
        }
    } else {
        match ot {
            0x01 => EntityKind::Text(read_text(frame)?),
            0x02 => {
                let mut attr = read_attr_common(frame)?;
                attr.handle = obj_h;
                EntityKind::Attrib(AttribEntity {
                    common: common.clone(),
                    attr,
                })
            }
            0x03 => {
                let mut attr = read_attr_common(frame)?;
                attr.handle = obj_h;
                let prompt = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
                let version = if ver >= CadVersion::R2010 { frame.main.read_rc()? } else { 0 };
                EntityKind::Attdef(AttdefEntity { attr, prompt, version })
            }
            0x07 | 0x08 => EntityKind::Insert(read_insert(frame, ot == 0x08)?),
            0x0F => EntityKind::Polyline2D(Polyline2DEntity {
                flags: frame.main.read_bs_u16()?,
                curve_smooth_type: frame.main.read_bs_u16()?,
                default_start_width: frame.main.read_bd()?,
                default_end_width: frame.main.read_bd()?,
                thickness: frame.main.read_bt()?,
                elevation: frame.main.read_bd()?,
                extrusion: frame.main.read_be()?,
                ..Default::default()
            }),
            0x10 => EntityKind::Polyline3D(Polyline3DEntity {
                curve_smooth_type: u16::from(frame.main.read_rc()?),
                flags: u16::from(frame.main.read_rc()?),
                ..Default::default()
            }),
            0x11 => {
                let center = frame.main.read_3bd()?;
                let radius = frame.main.read_bd()?;
                let thickness = frame.main.read_bt()?;
                let extrusion = frame.main.read_be()?;
                let start_angle = frame.main.read_bd()?;
                let end_angle = frame.main.read_bd()?;
                EntityKind::Arc(ArcEntity {
                    center,
                    radius,
                    start_angle,
                    end_angle,
                    thickness,
                    extrusion,
                })
            }
            0x12 => EntityKind::Circle(CircleEntity {
                center: frame.main.read_3bd()?,
                radius: frame.main.read_bd()?,
                thickness: frame.main.read_bt()?,
                extrusion: frame.main.read_be()?,
            }),
            0x13 => {
                let r = &mut frame.main;
                let (start, end) = if ver == CadVersion::R13 || ver == CadVersion::R14 {
                    (r.read_3bd()?, r.read_3bd()?)
                } else {
                    let z_is_zero = r.read_bit()?;
                    let sx = r.read_rd()?;
                    let ex = r.read_dd(sx)?;
                    let sy = r.read_rd()?;
                    let ey = r.read_dd(sy)?;
                    let (sz, ez) = if z_is_zero {
                        (0.0, 0.0)
                    } else {
                        let s = r.read_rd()?;
                        (s, r.read_dd(s)?)
                    };
                    (Point3::new(sx, sy, sz), Point3::new(ex, ey, ez))
                };
                let thickness = r.read_bt()?;
                let extrusion = r.read_be()?;
                EntityKind::Line(LineEntity {
                    start,
                    end,
                    thickness,
                    extrusion,
                })
            }
            0x14..=0x1A => EntityKind::Dimension(read_dimension(frame, ot)?),
            0x1B => EntityKind::Point(PointEntity {
                position: frame.main.read_3bd()?,
                thickness: frame.main.read_bt()?,
                extrusion: frame.main.read_be()?,
                x_axis_angle: frame.main.read_bd()?,
            }),
            0x1C => {
                let r = &mut frame.main;
                let p0 = r.read_3bd()?;
                let p1 = r.read_3bd()?;
                let p2 = r.read_3bd()?;
                let p3 = r.read_3bd()?;
                let inv = r.read_bs()? as u8;
                EntityKind::Face3D(Face3DEntity {
                    corners: [p0, p1, p2, p3],
                    invisible_edges: inv,
                })
            }
            0x1D => EntityKind::PolyfaceMesh(PolyfaceMeshEntity {
                flags: 64,
                ..Default::default()
            }),
            0x1E => EntityKind::PolygonMesh(PolygonMeshEntity {
                flags: frame.main.read_bs_u16()?,
                smooth_type: frame.main.read_bs_u16()?,
                m_count: frame.main.read_bs_u16()?,
                n_count: frame.main.read_bs_u16()?,
                m_smooth_density: frame.main.read_bs_u16()?,
                n_smooth_density: frame.main.read_bs_u16()?,
                ..Default::default()
            }),
            0x1F | 0x20 => {
                let r = &mut frame.main;
                let thickness = r.read_bt()?;
                let elevation = r.read_bd()?;
                let c = [r.read_2rd()?, r.read_2rd()?, r.read_2rd()?, r.read_2rd()?];
                let extrusion = r.read_be()?;
                if ot == 0x1F {
                    EntityKind::Solid(SolidEntity {
                        corners: c,
                        elevation,
                        thickness,
                        extrusion,
                    })
                } else {
                    EntityKind::Trace(TraceEntity {
                        corners: c,
                        elevation,
                        thickness,
                        extrusion,
                    })
                }
            }
            0x21 => EntityKind::Shape(ShapeEntity {
                position: frame.main.read_3bd()?,
                size: frame.main.read_bd()?,
                rotation: frame.main.read_bd()?,
                width_factor: frame.main.read_bd()?,
                oblique_angle: frame.main.read_bd()?,
                thickness: frame.main.read_bd()?,
                name: read_str_from(frame.strings.as_mut(), &mut frame.main)?,
                style_handle: read_opt_handle(frame, obj_h),
                extrusion: frame.main.read_be()?,
            }),
            0x22 => EntityKind::Viewport(read_viewport(frame)?),
            0x23 => EntityKind::Ellipse(EllipseEntity {
                center: frame.main.read_3bd()?,
                major_axis: frame.main.read_3bd()?.to_vec3(),
                extrusion: frame.main.read_be()?,
                minor_ratio: frame.main.read_bd()?,
                start_param: frame.main.read_bd()?,
                end_param: frame.main.read_bd()?,
            }),
            0x24 => EntityKind::Spline(read_spline(frame)?),
            0x25..=0x27 => {
                let acis = read_acis(frame, obj_h)?;
                match ot {
                    0x25 => EntityKind::Region(acis),
                    0x26 => EntityKind::Solid3D(acis),
                    _ => EntityKind::Body(acis),
                }
            }
            0x28 => EntityKind::Ray(RayEntity {
                base_point: frame.main.read_3bd()?,
                direction: frame.main.read_3bd()?.to_vec3(),
            }),
            0x29 => EntityKind::XLine(XLineEntity {
                base_point: frame.main.read_3bd()?,
                direction: frame.main.read_3bd()?.to_vec3(),
            }),
            0x2C => EntityKind::MText(read_mtext(frame, obj_h)?),
            0x2D => EntityKind::Leader(read_leader(frame, obj_h)?),
            0x2E => EntityKind::Tolerance(ToleranceEntity {
                text: read_str_from(frame.strings.as_mut(), &mut frame.main)?,
                insertion_point: frame.main.read_3bd()?,
                x_axis_dir: frame.main.read_3bd()?.to_vec3(),
                extrusion: frame.main.read_3bd()?.to_vec3(),
                style_name: "STANDARD".to_string(),
                style_handle: read_opt_handle(frame, obj_h),
            }),
            0x2F => EntityKind::MLine(read_mline(frame, obj_h)?),
            0x4A => EntityKind::Ole2Frame(read_ole2frame(frame)?),
            _ => EntityKind::ProxyEntity(read_proxy_entity(frame, &format!("DWG_TYPE_{ot}"))?),
        }
    };

    Ok(ParsedDwgItem::Entity(Box::new(Entity { common, kind })))
}

fn read_opt_handle(frame: &mut ParsedObjectFrame<'_>, obj_h: Handle) -> Handle {
    if frame.handles.remaining_bits() >= 8 {
        frame.handles.read_handle(obj_h).map(|x| x.1).unwrap_or(Handle::NULL)
    } else {
        Handle::NULL
    }
}

fn read_text(frame: &mut ParsedObjectFrame<'_>) -> Result<TextEntity> {
    let ver = frame.main.version;
    let obj_h = frame.handle;
    let value = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
    let r = &mut frame.main;
    let _flags = if ver >= CadVersion::R2000 { r.read_rc()? } else { 0 };
    let insertion_point = r.read_2rd()?.to_3d(r.read_bd()?);
    let align_pt = if r.read_bit()? {
        Some(r.read_2dd(insertion_point.xy())?.to_3d(insertion_point.z))
    } else {
        None
    };
    let extrusion = r.read_be()?;
    let thickness = r.read_bt()?;
    let oblique_angle = r.read_bd()?;
    let rotation = r.read_bd()?;
    let height = r.read_bd()?;
    let width_factor = r.read_bd()?;
    let generation_flags = r.read_bs_u16()?;
    let h_align = r.read_bs()?;
    let v_align = r.read_bs()?;
    let style_handle = read_opt_handle(frame, obj_h);

    Ok(TextEntity {
        insertion_point,
        alignment_point: align_pt,
        height,
        value,
        rotation,
        oblique_angle,
        width_factor,
        thickness,
        extrusion,
        generation_flags,
        h_align,
        v_align,
        style_name: "STANDARD".to_string(),
        style_handle,
    })
}

fn read_attr_common(frame: &mut ParsedObjectFrame<'_>) -> Result<AttributeCommon> {
    let ver = frame.main.version;
    let obj_h = frame.handle;
    let value = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
    let tag = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
    let r = &mut frame.main;
    let insertion_point = r.read_2rd()?.to_3d(r.read_bd()?);
    let align_pt = if r.read_bit()? {
        Some(r.read_2rd()?.to_3d(insertion_point.z))
    } else {
        None
    };
    let extrusion = r.read_be()?;
    let thickness = r.read_bt()?;
    let oblique_angle = r.read_bd()?;
    let rotation = r.read_bd()?;
    let height = r.read_bd()?;
    let width_factor = r.read_bd()?;
    let generation_flags = r.read_bs_u16()?;
    let h_align = r.read_bs()?;
    let v_align = r.read_bs()?;
    let flags = r.read_rc()?;
    let field_length = r.read_bs()?;
    let lock_position = if ver >= CadVersion::R2007 { r.read_bit()? } else { false };
    let style_handle = read_opt_handle(frame, obj_h);

    Ok(AttributeCommon {
        handle: obj_h,
        insertion_point,
        alignment_point: align_pt,
        height,
        value,
        tag,
        flags,
        field_length,
        rotation,
        oblique_angle,
        width_factor,
        thickness,
        extrusion,
        generation_flags,
        h_align,
        v_align,
        style_name: "STANDARD".to_string(),
        style_handle,
        lock_position,
        mtext: None,
    })
}

fn read_insert(frame: &mut ParsedObjectFrame<'_>, is_minsert: bool) -> Result<InsertEntity> {
    let ver = frame.main.version;
    let obj_h = frame.handle;
    let r = &mut frame.main;
    let position = r.read_3bd()?;
    let scale = if ver >= CadVersion::R2000 {
        let sx = r.read_bd()?;
        let sy = r.read_bd()?;
        let sz = r.read_bd()?;
        Vec3::new(sx, sy, sz)
    } else {
        Vec3::new(r.read_bd()?, r.read_bd()?, r.read_bd()?)
    };
    let rotation = r.read_bd()?;
    let extrusion = r.read_be()?;
    let has_attribs = r.read_bit()?;
    let attr_count = if has_attribs && ver >= CadVersion::R2004 {
        r.read_bl_u32()? as usize
    } else {
        0
    };
    let (columns, rows, column_spacing, row_spacing) = if is_minsert {
        (
            r.read_bs_u16()?.max(1),
            r.read_bs_u16()?.max(1),
            r.read_bd()?,
            r.read_bd()?,
        )
    } else {
        (1, 1, 0.0, 0.0)
    };
    let block_handle = read_opt_handle(frame, obj_h);
    let _ = attr_count;
    let seqend_handle = if has_attribs && frame.handles.remaining_bits() >= 8 {
        read_opt_handle(frame, obj_h)
    } else {
        Handle::NULL
    };

    Ok(InsertEntity {
        block_name: String::new(),
        block_handle,
        position,
        scale,
        rotation,
        extrusion,
        columns,
        rows,
        column_spacing,
        row_spacing,
        attribs: Vec::new(),
        seqend_handle,
    })
}

fn read_lwpolyline(frame: &mut ParsedObjectFrame<'_>) -> Result<LwPolylineEntity> {
    let r = &mut frame.main;
    let flags = r.read_bs_u16()?;
    let constant_width = if (flags & 4) != 0 { Some(r.read_bd()?) } else { None };
    let elevation = if (flags & 8) != 0 { r.read_bd()? } else { 0.0 };
    let thickness = if (flags & 2) != 0 { r.read_bd()? } else { 0.0 };
    let extrusion = if (flags & 1) != 0 { r.read_3bd()?.to_vec3() } else { Vec3::Z_AXIS };

    let num_pts = (r.read_bl_u32()? as usize).min(1_000_000);
    let num_bulges = if (flags & 16) != 0 { r.read_bl_u32()? as usize } else { 0 };
    let num_widths = if (flags & 32) != 0 { r.read_bl_u32()? as usize } else { 0 };

    let mut vertices = Vec::with_capacity(num_pts);
    let mut prev = Point2::ZERO;
    for i in 0..num_pts {
        let p = if i == 0 || r.version <= CadVersion::R14 {
            r.read_2rd()?
        } else {
            r.read_2dd(prev)?
        };
        prev = p;
        vertices.push(LwVertex::new(p.x, p.y));
    }
    for v in vertices.iter_mut().take(num_bulges.min(num_pts)) {
        v.bulge = r.read_bd()?;
    }
    for v in vertices.iter_mut().take(num_widths.min(num_pts)) {
        v.start_width = r.read_bd()?;
        v.end_width = r.read_bd()?;
    }

    Ok(LwPolylineEntity {
        flags: if (flags & 512) != 0 { 1 } else { 0 } | if (flags & 256) != 0 { 128 } else { 0 },
        constant_width,
        elevation,
        thickness,
        extrusion,
        vertices,
    })
}

fn read_spline(frame: &mut ParsedObjectFrame<'_>) -> Result<SplineEntity> {
    let r = &mut frame.main;
    let scenario = r.read_bl()?;
    let degree = r.read_bl()?;
    let mut sp = SplineEntity {
        degree,
        ..Default::default()
    };

    if scenario == 2 {
        sp.fit_tolerance = r.read_bd()?;
        sp.start_tangent = Some(r.read_3bd()?.to_vec3());
        sp.end_tangent = Some(r.read_3bd()?.to_vec3());
        let num_fit = (r.read_bl_u32()? as usize).min(1_000_000);
        for _ in 0..num_fit {
            sp.fit_points.push(r.read_3bd()?);
        }
    } else {
        let rational = r.read_bit()?;
        let closed = r.read_bit()?;
        let periodic = r.read_bit()?;
        let mut fl = 8;
        if closed { fl |= 1; }
        if periodic { fl |= 2; }
        if rational { fl |= 4; }
        sp.flags = fl;
        sp.knot_tolerance = r.read_bd()?;
        sp.control_tolerance = r.read_bd()?;
        let num_knots = (r.read_bl_u32()? as usize).min(1_000_000);
        let num_ctrl = (r.read_bl_u32()? as usize).min(1_000_000);
        let weighted = r.read_bit()?;
        for _ in 0..num_knots {
            sp.knots.push(r.read_bd()?);
        }
        for _ in 0..num_ctrl {
            sp.control_points.push(r.read_3bd()?);
            if weighted {
                sp.weights.push(r.read_bd()?);
            }
        }
    }
    Ok(sp)
}

fn read_hatch(frame: &mut ParsedObjectFrame<'_>, is_mpolygon: bool) -> Result<HatchEntity> {
    let ver = frame.main.version;
    let obj_h = frame.handle;
    let mut grad = None;
    if ver >= CadVersion::R2004 {
        let is_grad = frame.main.read_bl()? != 0;
        let reserved = frame.main.read_bl_u32()?;
        let angle = frame.main.read_bd()?;
        let shift = frame.main.read_bd()?;
        let is_single = frame.main.read_bl()? != 0;
        let tint = frame.main.read_bd()?;
        let num_colors = (frame.main.read_bl_u32()? as usize).min(256);
        let mut colors = Vec::with_capacity(num_colors);
        for _ in 0..num_colors {
            let val = frame.main.read_bd()?;
            let col = frame.main.read_cmc(frame.strings.as_mut())?;
            colors.push((val, col));
        }
        let gname = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
        if is_grad {
            grad = Some(HatchGradient {
                is_gradient: true,
                reserved,
                angle,
                shift,
                is_single_color: is_single,
                tint,
                colors,
                name: gname,
            });
        }
    }

    let elevation = frame.main.read_bd()?;
    let extrusion = frame.main.read_3bd()?.to_vec3();
    let pattern_name = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
    let is_solid = frame.main.read_bit()?;
    let associative = frame.main.read_bit()?;
    let num_loops = (frame.main.read_bl_u32()? as usize).min(100_000);
    let mut loops = Vec::with_capacity(num_loops);

    for _ in 0..num_loops {
        let flags = frame.main.read_bl()?;
        let is_poly = (flags & 2) != 0;
        let mut lp = HatchBoundaryLoop {
            flags,
            ..Default::default()
        };
        if is_poly {
            let has_bulge = frame.main.read_bit()?;
            lp.polyline_closed = frame.main.read_bit()?;
            let vcnt = (frame.main.read_bl_u32()? as usize).min(1_000_000);
            for _ in 0..vcnt {
                let p = frame.main.read_2rd()?;
                let bulge = if has_bulge { frame.main.read_bd()? } else { 0.0 };
                lp.polyline_vertices.push(HatchPolyVertex {
                    x: p.x,
                    y: p.y,
                    bulge,
                });
            }
        } else {
            let ecnt = (frame.main.read_bl_u32()? as usize).min(1_000_000);
            for _ in 0..ecnt {
                let et = frame.main.read_rc()?;
                match et {
                    1 => lp.edges.push(HatchEdge::Line {
                        start: frame.main.read_2rd()?,
                        end: frame.main.read_2rd()?,
                    }),
                    2 => lp.edges.push(HatchEdge::Arc {
                        center: frame.main.read_2rd()?,
                        radius: frame.main.read_bd()?,
                        start_angle: frame.main.read_bd()?,
                        end_angle: frame.main.read_bd()?,
                        ccw: frame.main.read_bit()?,
                    }),
                    3 => lp.edges.push(HatchEdge::Ellipse {
                        center: frame.main.read_2rd()?,
                        major_axis: frame.main.read_2rd()?,
                        minor_ratio: frame.main.read_bd()?,
                        start_angle: frame.main.read_bd()?,
                        end_angle: frame.main.read_bd()?,
                        ccw: frame.main.read_bit()?,
                    }),
                    4 => {
                        let degree = frame.main.read_bl()?;
                        let rational = frame.main.read_bit()?;
                        let periodic = frame.main.read_bit()?;
                        let nk = (frame.main.read_bl_u32()? as usize).min(100_000);
                        let nc = (frame.main.read_bl_u32()? as usize).min(100_000);
                        let mut knots = Vec::with_capacity(nk);
                        for _ in 0..nk { knots.push(frame.main.read_bd()?); }
                        let mut ctrl = Vec::with_capacity(nc);
                        let mut weights = Vec::new();
                        for _ in 0..nc {
                            ctrl.push(frame.main.read_2rd()?);
                            if rational {
                                weights.push(frame.main.read_bd()?);
                            }
                        }
                        lp.edges.push(HatchEdge::Spline {
                            degree,
                            rational,
                            periodic,
                            knots,
                            control_points: ctrl,
                            weights,
                            fit_points: Vec::new(),
                            start_tangent: None,
                            end_tangent: None,
                        });
                    }
                    _ => break,
                }
            }
        }
        let n_src = (frame.main.read_bl_u32()? as usize).min(100_000);
        for _ in 0..n_src {
            lp.source_handles.push(read_opt_handle(frame, obj_h));
        }
        loops.push(lp);
    }

    let hatch_style = frame.main.read_bs()?;
    let pattern_type = frame.main.read_bs()?;
    let mut pattern_angle = 0.0;
    let mut pattern_scale = 1.0;
    let mut double_hatch = false;
    let mut pattern_lines = Vec::new();
    if !is_solid {
        pattern_angle = frame.main.read_bd()?;
        pattern_scale = frame.main.read_bd()?;
        double_hatch = frame.main.read_bit()?;
        let nlines = (frame.main.read_bs_u16()? as usize).min(4096);
        for _ in 0..nlines {
            let angle = frame.main.read_bd()?;
            let base_point = frame.main.read_2bd()?;
            let offset = frame.main.read_2bd()?;
            let ndash = (frame.main.read_bs_u16()? as usize).min(1024);
            let mut dashes = Vec::with_capacity(ndash);
            for _ in 0..ndash { dashes.push(frame.main.read_bd()?); }
            pattern_lines.push(HatchPatternLine {
                angle,
                base_point,
                offset,
                dashes,
            });
        }
    }
    let pixel_size = frame.main.read_bd()?;
    let n_seeds = (frame.main.read_bl_u32()? as usize).min(100_000);
    let mut seed_points = Vec::with_capacity(n_seeds);
    for _ in 0..n_seeds {
        seed_points.push(frame.main.read_2rd()?);
    }

    Ok(HatchEntity {
        elevation,
        extrusion,
        pattern_name,
        is_solid,
        associative,
        hatch_style,
        pattern_type,
        pattern_angle,
        pattern_scale,
        double_hatch,
        pixel_size,
        gradient: grad,
        loops,
        pattern_lines,
        seed_points,
        is_mpolygon,
    })
}

fn read_dimension(frame: &mut ParsedObjectFrame<'_>, ot: u16) -> Result<DimensionEntity> {
    let ver = frame.main.version;
    let obj_h = frame.handle;
    let class_version = if ver >= CadVersion::R2010 { frame.main.read_rc()? } else { 0 };
    let extrusion = frame.main.read_3bd()?.to_vec3();
    let text_midpoint = frame.main.read_2rd()?.to_3d(frame.main.read_bd()?);
    let _flags = frame.main.read_rc()?;
    let user_text = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
    let r = &mut frame.main;
    let text_rotation = r.read_bd()?;
    let horizontal_direction = r.read_bd()?;
    let _ins_scl = r.read_3bd()?;
    let _ins_rot = r.read_bd()?;
    let attachment_point = if ver >= CadVersion::R2000 { r.read_bs()? } else { 5 };
    let line_spacing_style = if ver >= CadVersion::R2000 { r.read_bs()? } else { 1 };
    let line_spacing_factor = if ver >= CadVersion::R2000 { r.read_bd()? } else { 1.0 };
    let actual_measurement = if ver >= CadVersion::R2000 { r.read_bd()? } else { 0.0 };
    let definition_point = r.read_3bd()?;

    let (kind, type_flag) = match ot {
        0x14 => {
            let p13 = r.read_3bd()?;
            let p14 = r.read_3bd()?;
            let is_x = (r.read_rc()? & 1) != 0;
            (
                DimensionKind::Ordinate {
                    feature_location: p13,
                    leader_endpoint: p14,
                    is_x_type: is_x,
                },
                6u8 | if is_x { 64 } else { 0 },
            )
        }
        0x15 => {
            let p13 = r.read_3bd()?;
            let p14 = r.read_3bd()?;
            let rot = r.read_bd()?;
            let obl = r.read_bd()?;
            (
                DimensionKind::Rotated {
                    ext_line1_start: p13,
                    ext_line2_start: p14,
                    rotation_angle: rot,
                    oblique_angle: obl,
                },
                0u8,
            )
        }
        0x16 => {
            let p13 = r.read_3bd()?;
            let p14 = r.read_3bd()?;
            let obl = r.read_bd()?;
            (
                DimensionKind::Aligned {
                    ext_line1_start: p13,
                    ext_line2_start: p14,
                    oblique_angle: obl,
                },
                1u8,
            )
        }
        0x17 => {
            let p13 = r.read_3bd()?;
            let p14 = r.read_3bd()?;
            let p15 = r.read_3bd()?;
            (
                DimensionKind::Angular3Point {
                    ext_line1_start: p13,
                    ext_line2_start: p14,
                    vertex_point: p15,
                },
                5u8,
            )
        }
        0x18 => {
            let p13 = r.read_3bd()?;
            let p14 = r.read_3bd()?;
            let p15 = r.read_3bd()?;
            let p16 = r.read_3bd()?;
            (
                DimensionKind::Angular2Line {
                    line1_start: p13,
                    line1_end: p14,
                    line2_start: p15,
                    arc_point: p16,
                },
                2u8,
            )
        }
        0x19 => {
            let chord = r.read_3bd()?;
            let llen = r.read_bd()?;
            (
                DimensionKind::Radius {
                    chord_point: chord,
                    leader_length: llen,
                },
                4u8,
            )
        }
        _ => {
            let chord = r.read_3bd()?;
            let llen = r.read_bd()?;
            (
                DimensionKind::Diameter {
                    chord_point: chord,
                    leader_length: llen,
                },
                3u8,
            )
        }
    };

    let style_handle = read_opt_handle(frame, obj_h);
    let block_handle = read_opt_handle(frame, obj_h);

    Ok(DimensionEntity {
        common: DimensionCommon {
            version: class_version,
            block_handle,
            definition_point,
            text_midpoint,
            dim_type_flags: type_flag,
            attachment_point,
            line_spacing_style,
            line_spacing_factor,
            actual_measurement,
            user_text,
            text_rotation,
            horizontal_direction,
            extrusion,
            style_handle,
            ..Default::default()
        },
        kind,
    })
}

fn read_mtext(frame: &mut ParsedObjectFrame<'_>, obj_h: Handle) -> Result<MTextEntity> {
    let ver = frame.main.version;
    let r = &mut frame.main;
    let insertion_point = r.read_3bd()?;
    let extrusion = r.read_3bd()?.to_vec3();
    let x_axis_dir = r.read_3bd()?.to_vec3();
    let rect_width = r.read_bd()?;
    let rect_height = if ver >= CadVersion::R2007 { r.read_bd()? } else { 0.0 };
    let text_height = r.read_bd()?;
    let attachment_point = r.read_bs()?;
    let drawing_direction = r.read_bs()?;
    let _ext_ht = r.read_bd()?;
    let _ext_wd = r.read_bd()?;
    let value = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
    let line_spacing_style = if ver >= CadVersion::R2000 { frame.main.read_bs()? } else { 1 };
    let line_spacing_factor = if ver >= CadVersion::R2000 { frame.main.read_bd()? } else { 1.0 };
    let style_handle = read_opt_handle(frame, obj_h);

    Ok(MTextEntity {
        insertion_point,
        extrusion,
        x_axis_dir,
        text_height,
        rect_width,
        rect_height,
        attachment_point,
        drawing_direction,
        line_spacing_style,
        line_spacing_factor,
        value,
        style_handle,
        ..Default::default()
    })
}

fn read_leader(frame: &mut ParsedObjectFrame<'_>, obj_h: Handle) -> Result<LeaderEntity> {
    let r = &mut frame.main;
    let _unknown = r.read_bit()?;
    let annotation_type = r.read_bs()?;
    let path_type = r.read_bs()?;
    let np = (r.read_bl_u32()? as usize).min(100_000);
    let mut vertices = Vec::with_capacity(np);
    for _ in 0..np { vertices.push(r.read_3bd()?); }
    let extrusion = r.read_3bd()?.to_vec3();
    let x_axis_dir = r.read_3bd()?.to_vec3();
    let text_height = r.read_bd()?;
    let text_width = r.read_bd()?;
    let has_hookline = r.read_bit()?;
    let has_arrowhead = r.read_bit()?;
    let hookline_direction = r.read_bs()?;
    let annotation_handle = read_opt_handle(frame, obj_h);
    let style_handle = read_opt_handle(frame, obj_h);
    Ok(LeaderEntity {
        style_handle,
        has_arrowhead,
        path_type,
        annotation_type,
        hookline_direction,
        has_hookline,
        text_height,
        text_width,
        vertices,
        annotation_handle,
        extrusion,
        x_axis_dir,
        ..Default::default()
    })
}

fn read_mline(frame: &mut ParsedObjectFrame<'_>, obj_h: Handle) -> Result<MLineEntity> {
    let r = &mut frame.main;
    let scale = r.read_bd()?;
    let justification = r.read_rc()?;
    let start_point = r.read_3bd()?;
    let extrusion = r.read_3bd()?.to_vec3();
    let flags = r.read_bs_u16()?;
    let num_lines_in_style = r.read_rc()?;
    let nv = (r.read_bs_u16()? as usize).min(100_000);
    let mut vertices = Vec::with_capacity(nv);
    for _ in 0..nv {
        vertices.push(MLineVertex {
            position: r.read_3bd()?,
            direction: r.read_3bd()?.to_vec3(),
            miter_direction: r.read_3bd()?.to_vec3(),
            ..Default::default()
        });
    }
    let style_handle = read_opt_handle(frame, obj_h);
    Ok(MLineEntity {
        style_handle,
        scale,
        justification,
        flags,
        extrusion,
        start_point,
        num_lines_in_style,
        vertices,
        ..Default::default()
    })
}

fn read_viewport(frame: &mut ParsedObjectFrame<'_>) -> Result<ViewportEntity> {
    let r = &mut frame.main;
    Ok(ViewportEntity {
        center: r.read_3bd()?,
        width: r.read_bd()?,
        height: r.read_bd()?,
        view_target: r.read_3bd()?,
        view_dir: r.read_3bd()?.to_vec3(),
        twist_angle: r.read_bd()?,
        view_height: r.read_bd()?,
        lens_length: r.read_bd()?,
        front_clip: r.read_bd()?,
        back_clip: r.read_bd()?,
        snap_angle: r.read_bd()?,
        view_center: r.read_2rd()?,
        snap_base: r.read_2rd()?,
        snap_spacing: r.read_2rd()?,
        grid_spacing: r.read_2rd()?,
        circle_zoom: r.read_bs()?,
        id: r.read_bs()?,
        status: r.read_bs()?,
        flags: r.read_bl_u32()?,
        ..Default::default()
    })
}

fn read_acis(frame: &mut ParsedObjectFrame<'_>, obj_h: Handle) -> Result<AcisEntityData> {
    let empty = frame.main.read_bit()?;
    if empty {
        return Ok(AcisEntityData {
            empty: true,
            ..Default::default()
        });
    }
    let version = frame.main.read_bs()?;
    let mut data_bytes = Vec::new();
    while frame.main.remaining_bits() >= 32 {
        let len = (frame.main.read_bl_u32()? as usize).min(10_000_000);
        if len == 0 {
            break;
        }
        if len <= frame.main.remaining_bits() / 8 {
            let chunk = frame.main.read_bytes(len)?;
            data_bytes.extend_from_slice(&chunk);
        } else {
            break;
        }
    }
    let is_sab = data_bytes.starts_with(b"ACIS BinaryFile") || version >= 2;
    let (format, sat_lines, sab_bytes) = if is_sab {
        (Some(AcisFormat::Sab), Vec::new(), data_bytes)
    } else {
        let text = String::from_utf8_lossy(&data_bytes);
        (
            Some(AcisFormat::Sat),
            text.lines().map(|l| l.to_string()).collect(),
            Vec::new(),
        )
    };
    let hh = read_opt_handle(frame, obj_h);
    Ok(AcisEntityData {
        empty: false,
        version,
        format,
        sat_lines,
        sab_bytes,
        history_handle: if hh.is_null() { None } else { Some(hh) },
        ..Default::default()
    })
}

fn read_raster(frame: &mut ParsedObjectFrame<'_>) -> Result<RasterImageEntity> {
    let obj_h = frame.handle;
    let r = &mut frame.main;
    let class_version = r.read_bl()?;
    let insertion_point = r.read_3bd()?;
    let u_vector = r.read_3bd()?.to_vec3();
    let v_vector = r.read_3bd()?.to_vec3();
    let image_size = r.read_2rd()?;
    let display_flags = r.read_bs_u16()?;
    let clipping_enabled = r.read_bit()?;
    let brightness = r.read_rc()? as i8;
    let contrast = r.read_rc()? as i8;
    let fade = r.read_rc()? as i8;
    let clip_boundary_type = r.read_bs()?;
    let nclip = (r.read_bl_u32()? as usize).min(100_000);
    let mut clip_vertices = Vec::with_capacity(nclip);
    for _ in 0..nclip { clip_vertices.push(r.read_2rd()?); }
    let image_def_handle = read_opt_handle(frame, obj_h);
    let reactor_handle = read_opt_handle(frame, obj_h);
    Ok(RasterImageEntity {
        class_version,
        insertion_point,
        u_vector,
        v_vector,
        image_size,
        image_def_handle,
        display_flags,
        clipping_enabled,
        brightness,
        contrast,
        fade,
        reactor_handle,
        clip_boundary_type,
        clip_vertices,
    })
}

fn read_table(frame: &mut ParsedObjectFrame<'_>) -> Result<TableEntity> {
    let obj_h = frame.handle;
    let r = &mut frame.main;
    let insertion_point = r.read_3bd()?;
    let direction = r.read_3bd()?.to_vec3();
    let normal = r.read_3bd()?.to_vec3();
    let num_rows = (r.read_bl_u32()? as usize).min(10_000);
    let num_cols = (r.read_bl_u32()? as usize).min(10_000);
    let mut row_heights = Vec::with_capacity(num_rows);
    for _ in 0..num_rows { row_heights.push(r.read_bd()?); }
    let mut col_widths = Vec::with_capacity(num_cols);
    for _ in 0..num_cols { col_widths.push(r.read_bd()?); }
    let n_cells = (r.read_bl_u32()? as usize).min(100_000);
    let mut cells = Vec::with_capacity(n_cells);
    for idx in 0..n_cells {
        let cell_type = frame.main.read_bs()?;
        let text = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
        cells.push(TableCell {
            row: idx.checked_div(num_cols).unwrap_or(0),
            col: idx.checked_rem(num_cols).unwrap_or(0),
            cell_type,
            text,
            ..Default::default()
        });
    }
    let table_style_handle = read_opt_handle(frame, obj_h);
    Ok(TableEntity {
        insertion_point,
        direction,
        normal,
        table_style_handle,
        num_rows,
        num_cols,
        row_heights,
        col_widths,
        cells,
        ..Default::default()
    })
}

fn read_mleader(frame: &mut ParsedObjectFrame<'_>) -> Result<MLeaderEntity> {
    let obj_h = frame.handle;
    let r = &mut frame.main;
    let class_version = r.read_bs()?;
    let leader_type = r.read_bs()?;
    let content_type = r.read_bs()?;
    let scale = r.read_bd()?;
    let arrow_size = r.read_bd()?;
    let label_position = r.read_3bd()?;
    let base_point = r.read_3bd()?;
    let normal = r.read_3bd()?.to_vec3();
    let txt = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
    let n_branches = (frame.main.read_bl_u32()? as usize).min(1024);
    let mut branches = Vec::with_capacity(n_branches);
    for bi in 0..n_branches {
        let nl = (frame.main.read_bl_u32()? as usize).min(1024);
        let mut lines = Vec::with_capacity(nl);
        for li in 0..nl {
            let nv = (frame.main.read_bl_u32()? as usize).min(10_000);
            let mut verts = Vec::with_capacity(nv);
            for _ in 0..nv { verts.push(frame.main.read_3bd()?); }
            lines.push(MLeaderLine { vertices: verts, line_index: li as i32 });
        }
        branches.push(MLeaderBranch { leader_index: bi as i32, lines, ..Default::default() });
    }
    let style_handle = read_opt_handle(frame, obj_h);
    Ok(MLeaderEntity {
        class_version,
        style_handle,
        content_type,
        leader_type,
        scale,
        arrow_size,
        label_position,
        base_point,
        normal,
        mtext: if txt.is_empty() { None } else { Some(MLeaderText { text: txt, ..Default::default() }) },
        branches,
        ..Default::default()
    })
}

fn read_mesh(frame: &mut ParsedObjectFrame<'_>) -> Result<SubDMeshEntity> {
    let r = &mut frame.main;
    let version = r.read_bs()?;
    let blend_crease = r.read_bit()?;
    let subdivision_levels = r.read_bl()?;
    let nv = (r.read_bl_u32()? as usize).min(1_000_000);
    let mut vertices = Vec::with_capacity(nv);
    for _ in 0..nv { vertices.push(r.read_3bd()?); }
    let nf = (r.read_bl_u32()? as usize).min(1_000_000);
    let mut faces = Vec::with_capacity(nf);
    for _ in 0..nf {
        let k = (r.read_bl_u32()? as usize).min(1024);
        let mut face = Vec::with_capacity(k);
        for _ in 0..k { face.push(r.read_bl_u32()?); }
        faces.push(face);
    }
    Ok(SubDMeshEntity {
        version,
        blend_crease,
        subdivision_levels,
        vertices,
        faces,
        edges: Vec::new(),
    })
}

fn read_ole2frame(frame: &mut ParsedObjectFrame<'_>) -> Result<Ole2FrameEntity> {
    let r = &mut frame.main;
    let flags = r.read_bs_u16()?;
    let mode = r.read_bs_u16()?;
    let len = (r.read_bl_u32()? as usize).min(10_000_000);
    let binary_data = if len <= r.remaining_bits() / 8 {
        r.read_bytes(len)?
    } else {
        Vec::new()
    };
    Ok(Ole2FrameEntity {
        version: flags,
        mode,
        binary_data,
        ..Default::default()
    })
}

fn read_underlay(frame: &mut ParsedObjectFrame<'_>, kind: UnderlayKind) -> Result<UnderlayEntity> {
    let obj_h = frame.handle;
    let r = &mut frame.main;
    let insertion_point = r.read_3bd()?;
    let scale = Vec3::new(r.read_bd()?, r.read_bd()?, r.read_bd()?);
    let rotation = r.read_bd()?;
    let extrusion = r.read_3bd()?.to_vec3();
    let flags = r.read_rc()?;
    let contrast = r.read_rc()?;
    let fade = r.read_rc()?;
    let definition_handle = read_opt_handle(frame, obj_h);
    Ok(UnderlayEntity {
        kind,
        insertion_point,
        scale,
        rotation,
        extrusion,
        definition_handle,
        flags,
        contrast,
        fade,
        clip_boundary: Vec::new(),
    })
}

fn read_proxy_entity(frame: &mut ParsedObjectFrame<'_>, dxf_name: &str) -> Result<ProxyEntityData> {
    let mut refs = Vec::new();
    let obj_h = frame.handle;
    while frame.handles.remaining_bits() >= 8 {
        if let Ok((_, h)) = frame.handles.read_handle(obj_h) {
            refs.push(h);
        } else {
            break;
        }
    }
    Ok(ProxyEntityData {
        class_id: frame.obj_type,
        dxf_name: dxf_name.to_string(),
        raw_dwg_bits: Some(frame.raw_payload.to_vec()),
        raw_dwg_bit_size: frame.obj_size_bits as u32,
        references: refs,
        ..Default::default()
    })
}

// ============================================================================
// Entity Writers
// ============================================================================

/// Serializes an [`Entity`] into `(obj_type, main, strings, handles)`.
pub fn write_dwg_entity(
    entity: &Entity,
    doc: &Document,
    version: CadVersion,
    cp: CodePage,
) -> (u16, BitWriter, BitWriter, BitWriter) {
    let mut w = BitWriter::new(version, cp);
    let mut ss = BitWriter::new(version, cp);
    let mut hw = BitWriter::new(version, cp);

    let mut ss_opt = if version.uses_string_stream_dwg() {
        Some(&mut ss)
    } else {
        None
    };

    write_entity_common(&entity.common, &mut w, ss_opt.as_deref_mut(), &mut hw);
    let class_num = |name: &str| -> u16 {
        doc.classes
            .get_by_dxf_name(name)
            .map(|c| c.class_number)
            .unwrap_or(500)
    };

    let ot = match &entity.kind {
        EntityKind::Text(t) => {
            write_str_to(ss_opt.as_deref_mut(), &mut w, &t.value);
            if version >= CadVersion::R2000 { w.write_rc(0); }
            w.write_2rd(t.insertion_point.xy());
            w.write_bd(t.insertion_point.z);
            if let Some(ap) = t.alignment_point {
                w.write_bit(true);
                w.write_2dd(ap.xy(), t.insertion_point.xy());
            } else {
                w.write_bit(false);
            }
            w.write_be(t.extrusion);
            w.write_bt(t.thickness);
            w.write_bd(t.oblique_angle);
            w.write_bd(t.rotation);
            w.write_bd(t.height);
            w.write_bd(t.width_factor);
            w.write_bs_u16(t.generation_flags);
            w.write_bs(t.h_align);
            w.write_bs(t.v_align);
            hw.write_handle(5, t.style_handle);
            0x01
        }
        EntityKind::Attrib(a) => {
            write_attr_common(&a.attr, &mut w, ss_opt.as_deref_mut(), &mut hw, false, "");
            0x02
        }
        EntityKind::Attdef(a) => {
            write_attr_common(&a.attr, &mut w, ss_opt.as_deref_mut(), &mut hw, true, &a.prompt);
            if version >= CadVersion::R2010 { w.write_rc(a.version); }
            0x03
        }
        EntityKind::Insert(ins) => {
            w.write_3bd(ins.position);
            w.write_bd(ins.scale.x);
            w.write_bd(ins.scale.y);
            w.write_bd(ins.scale.z);
            w.write_bd(ins.rotation);
            w.write_be(ins.extrusion);
            w.write_bit(!ins.attribs.is_empty());
            if !ins.attribs.is_empty() && version >= CadVersion::R2004 {
                w.write_bl_u32(ins.attribs.len() as u32);
            }
            let is_minsert = ins.columns > 1 || ins.rows > 1;
            if is_minsert {
                w.write_bs_u16(ins.columns);
                w.write_bs_u16(ins.rows);
                w.write_bd(ins.column_spacing);
                w.write_bd(ins.row_spacing);
            }
            hw.write_handle(5, ins.block_handle);
            if !ins.attribs.is_empty() {
                hw.write_handle(3, ins.seqend_handle);
            }
            if is_minsert { 0x08 } else { 0x07 }
        }
        EntityKind::Polyline2D(p2) => {
            w.write_bs_u16(p2.flags);
            w.write_bs_u16(p2.curve_smooth_type);
            w.write_bd(p2.default_start_width);
            w.write_bd(p2.default_end_width);
            w.write_bt(p2.thickness);
            w.write_bd(p2.elevation);
            w.write_be(p2.extrusion);
            0x0F
        }
        EntityKind::Polyline3D(p3) => {
            w.write_rc(p3.curve_smooth_type as u8);
            w.write_rc(p3.flags as u8);
            0x10
        }
        EntityKind::Arc(a) => {
            w.write_3bd(a.center);
            w.write_bd(a.radius);
            w.write_bt(a.thickness);
            w.write_be(a.extrusion);
            w.write_bd(a.start_angle);
            w.write_bd(a.end_angle);
            0x11
        }
        EntityKind::Circle(c) => {
            w.write_3bd(c.center);
            w.write_bd(c.radius);
            w.write_bt(c.thickness);
            w.write_be(c.extrusion);
            0x12
        }
        EntityKind::Line(l) => {
            if version <= CadVersion::R14 {
                w.write_3bd(l.start);
                w.write_3bd(l.end);
            } else {
                let z0 = l.start.z == 0.0 && l.end.z == 0.0;
                w.write_bit(z0);
                w.write_rd(l.start.x);
                w.write_dd(l.end.x, l.start.x);
                w.write_rd(l.start.y);
                w.write_dd(l.end.y, l.start.y);
                if !z0 {
                    w.write_rd(l.start.z);
                    w.write_dd(l.end.z, l.start.z);
                }
            }
            w.write_bt(l.thickness);
            w.write_be(l.extrusion);
            0x13
        }
        EntityKind::Dimension(d) => write_dimension(d, &mut w, ss_opt.as_deref_mut(), &mut hw),
        EntityKind::Point(p) => {
            w.write_3bd(p.position);
            w.write_bt(p.thickness);
            w.write_be(p.extrusion);
            w.write_bd(p.x_axis_angle);
            0x1B
        }
        EntityKind::Face3D(f) => {
            for &c in &f.corners { w.write_3bd(c); }
            w.write_bs(i16::from(f.invisible_edges));
            0x1C
        }
        EntityKind::PolyfaceMesh(_) => 0x1D,
        EntityKind::PolygonMesh(pm) => {
            w.write_bs_u16(pm.flags);
            w.write_bs_u16(pm.smooth_type);
            w.write_bs_u16(pm.m_count);
            w.write_bs_u16(pm.n_count);
            w.write_bs_u16(pm.m_smooth_density);
            w.write_bs_u16(pm.n_smooth_density);
            0x1E
        }
        EntityKind::Solid(s) => {
            w.write_bt(s.thickness);
            w.write_bd(s.elevation);
            for &c in &s.corners { w.write_2rd(c); }
            w.write_be(s.extrusion);
            0x1F
        }
        EntityKind::Trace(t) => {
            w.write_bt(t.thickness);
            w.write_bd(t.elevation);
            for &c in &t.corners { w.write_2rd(c); }
            w.write_be(t.extrusion);
            0x20
        }
        EntityKind::Shape(s) => {
            w.write_3bd(s.position);
            w.write_bd(s.size);
            w.write_bd(s.rotation);
            w.write_bd(s.width_factor);
            w.write_bd(s.oblique_angle);
            w.write_bd(s.thickness);
            write_str_to(ss_opt.as_deref_mut(), &mut w, &s.name);
            hw.write_handle(5, s.style_handle);
            w.write_be(s.extrusion);
            0x21
        }
        EntityKind::Viewport(vp) => {
            w.write_3bd(vp.center);
            w.write_bd(vp.width);
            w.write_bd(vp.height);
            w.write_3bd(vp.view_target);
            w.write_3bd(vp.view_dir.to_point3());
            w.write_bd(vp.twist_angle);
            w.write_bd(vp.view_height);
            w.write_bd(vp.lens_length);
            w.write_bd(vp.front_clip);
            w.write_bd(vp.back_clip);
            w.write_bd(vp.snap_angle);
            w.write_2rd(vp.view_center);
            w.write_2rd(vp.snap_base);
            w.write_2rd(vp.snap_spacing);
            w.write_2rd(vp.grid_spacing);
            w.write_bs(vp.circle_zoom);
            w.write_bs(vp.id);
            w.write_bs(vp.status);
            w.write_bl_u32(vp.flags);
            0x22
        }
        EntityKind::Ellipse(e) => {
            w.write_3bd(e.center);
            w.write_3bd(e.major_axis.to_point3());
            w.write_be(e.extrusion);
            w.write_bd(e.minor_ratio);
            w.write_bd(e.start_param);
            w.write_bd(e.end_param);
            0x23
        }
        EntityKind::Spline(sp) => {
            let scenario = if sp.control_points.is_empty() && !sp.fit_points.is_empty() { 2 } else { 1 };
            w.write_bl(scenario);
            w.write_bl(sp.degree);
            if scenario == 2 {
                w.write_bd(sp.fit_tolerance);
                w.write_3bd(sp.start_tangent.unwrap_or(Vec3::X_AXIS).to_point3());
                w.write_3bd(sp.end_tangent.unwrap_or(Vec3::X_AXIS).to_point3());
                w.write_bl_u32(sp.fit_points.len() as u32);
                for &fp in &sp.fit_points { w.write_3bd(fp); }
            } else {
                let weighted = sp.weights.len() == sp.control_points.len() && !sp.weights.is_empty();
                w.write_bit(sp.is_rational());
                w.write_bit(sp.is_closed());
                w.write_bit(sp.is_periodic());
                w.write_bd(sp.knot_tolerance);
                w.write_bd(sp.control_tolerance);
                w.write_bl_u32(sp.knots.len() as u32);
                w.write_bl_u32(sp.control_points.len() as u32);
                w.write_bit(weighted);
                for &k in &sp.knots { w.write_bd(k); }
                for (idx, &cp) in sp.control_points.iter().enumerate() {
                    w.write_3bd(cp);
                    if weighted { w.write_bd(sp.weights[idx]); }
                }
            }
            0x24
        }
        EntityKind::Region(a) => { write_acis(a, &mut w, &mut hw); 0x25 }
        EntityKind::Solid3D(a) => { write_acis(a, &mut w, &mut hw); 0x26 }
        EntityKind::Body(a) => { write_acis(a, &mut w, &mut hw); 0x27 }
        EntityKind::Ray(r) => { w.write_3bd(r.base_point); w.write_3bd(r.direction.to_point3()); 0x28 }
        EntityKind::XLine(x) => { w.write_3bd(x.base_point); w.write_3bd(x.direction.to_point3()); 0x29 }
        EntityKind::MText(m) => {
            w.write_3bd(m.insertion_point);
            w.write_3bd(m.extrusion.to_point3());
            w.write_3bd(m.x_axis_dir.to_point3());
            w.write_bd(m.rect_width);
            if version >= CadVersion::R2007 { w.write_bd(m.rect_height); }
            w.write_bd(m.text_height);
            w.write_bs(m.attachment_point);
            w.write_bs(m.drawing_direction);
            w.write_bd(0.0);
            w.write_bd(0.0);
            write_str_to(ss_opt.as_deref_mut(), &mut w, &m.value);
            if version >= CadVersion::R2000 {
                w.write_bs(m.line_spacing_style);
                w.write_bd(m.line_spacing_factor);
            }
            hw.write_handle(5, m.style_handle);
            0x2C
        }
        EntityKind::Leader(l) => {
            w.write_bit(false);
            w.write_bs(l.annotation_type);
            w.write_bs(l.path_type);
            w.write_bl_u32(l.vertices.len() as u32);
            for &v in &l.vertices { w.write_3bd(v); }
            w.write_3bd(l.extrusion.to_point3());
            w.write_3bd(l.x_axis_dir.to_point3());
            w.write_bd(l.text_height);
            w.write_bd(l.text_width);
            w.write_bit(l.has_hookline);
            w.write_bit(l.has_arrowhead);
            w.write_bs(l.hookline_direction);
            hw.write_handle(4, l.annotation_handle);
            hw.write_handle(5, l.style_handle);
            0x2D
        }
        EntityKind::Tolerance(t) => {
            write_str_to(ss_opt.as_deref_mut(), &mut w, &t.text);
            w.write_3bd(t.insertion_point);
            w.write_3bd(t.x_axis_dir.to_point3());
            w.write_3bd(t.extrusion.to_point3());
            hw.write_handle(5, t.style_handle);
            0x2E
        }
        EntityKind::MLine(m) => {
            w.write_bd(m.scale);
            w.write_rc(m.justification);
            w.write_3bd(m.start_point);
            w.write_3bd(m.extrusion.to_point3());
            w.write_bs_u16(m.flags);
            w.write_rc(m.num_lines_in_style);
            w.write_bs_u16(m.vertices.len() as u16);
            for v in &m.vertices {
                w.write_3bd(v.position);
                w.write_3bd(v.direction.to_point3());
                w.write_3bd(v.miter_direction.to_point3());
            }
            hw.write_handle(5, m.style_handle);
            0x2F
        }
        EntityKind::Ole2Frame(o) => {
            w.write_bs_u16(o.version);
            w.write_bs_u16(o.mode);
            w.write_bl_u32(o.binary_data.len() as u32);
            w.write_bytes(&o.binary_data);
            0x4A
        }
        EntityKind::LwPolyline(lp) => {
            let mut fl = 0u16;
            if !lp.extrusion.is_default_z() { fl |= 1; }
            if lp.thickness != 0.0 { fl |= 2; }
            if lp.constant_width.is_some() { fl |= 4; }
            if lp.elevation != 0.0 { fl |= 8; }
            let has_bulges = lp.vertices.iter().any(|v| v.bulge != 0.0);
            let has_widths = lp.vertices.iter().any(|v| v.start_width != 0.0 || v.end_width != 0.0);
            if has_bulges { fl |= 16; }
            if has_widths { fl |= 32; }
            if (lp.flags & 128) != 0 { fl |= 256; }
            if lp.is_closed() { fl |= 512; }
            w.write_bs_u16(fl);
            if let Some(cw) = lp.constant_width { w.write_bd(cw); }
            if (fl & 8) != 0 { w.write_bd(lp.elevation); }
            if (fl & 2) != 0 { w.write_bd(lp.thickness); }
            if (fl & 1) != 0 { w.write_3bd(lp.extrusion.to_point3()); }
            w.write_bl_u32(lp.vertices.len() as u32);
            if has_bulges { w.write_bl_u32(lp.vertices.len() as u32); }
            if has_widths { w.write_bl_u32(lp.vertices.len() as u32); }
            let mut prev = Point2::ZERO;
            for (idx, v) in lp.vertices.iter().enumerate() {
                let pt = Point2::new(v.x, v.y);
                if idx == 0 || version <= CadVersion::R14 {
                    w.write_2rd(pt);
                } else {
                    w.write_2dd(pt, prev);
                }
                prev = pt;
            }
            if has_bulges {
                for v in &lp.vertices { w.write_bd(v.bulge); }
            }
            if has_widths {
                for v in &lp.vertices {
                    w.write_bd(v.start_width);
                    w.write_bd(v.end_width);
                }
            }
            class_num("LWPOLYLINE")
        }
        EntityKind::Hatch(h) => {
            if version >= CadVersion::R2004 {
                if let Some(g) = &h.gradient {
                    w.write_bl(1);
                    w.write_bl_u32(g.reserved);
                    w.write_bd(g.angle);
                    w.write_bd(g.shift);
                    w.write_bl(i32::from(g.is_single_color));
                    w.write_bd(g.tint);
                    w.write_bl_u32(g.colors.len() as u32);
                    for (val, col) in &g.colors {
                        w.write_bd(*val);
                        w.write_cmc(col, ss_opt.as_deref_mut());
                    }
                    write_str_to(ss_opt.as_deref_mut(), &mut w, &g.name);
                } else {
                    w.write_bl(0);
                    w.write_bl(0);
                    w.write_bd(0.0);
                    w.write_bd(0.0);
                    w.write_bl(0);
                    w.write_bd(1.0);
                    w.write_bl(0);
                    write_str_to(ss_opt.as_deref_mut(), &mut w, "");
                }
            }
            w.write_bd(h.elevation);
            w.write_3bd(h.extrusion.to_point3());
            write_str_to(ss_opt.as_deref_mut(), &mut w, &h.pattern_name);
            w.write_bit(h.is_solid);
            w.write_bit(h.associative);
            w.write_bl_u32(h.loops.len() as u32);
            for lp in &h.loops {
                let is_poly = !lp.polyline_vertices.is_empty();
                let flags = if is_poly { lp.flags | 2 } else { lp.flags & !2 };
                w.write_bl(flags);
                if is_poly {
                    let has_bulge = lp.polyline_vertices.iter().any(|v| v.bulge != 0.0);
                    w.write_bit(has_bulge);
                    w.write_bit(lp.polyline_closed);
                    w.write_bl_u32(lp.polyline_vertices.len() as u32);
                    for v in &lp.polyline_vertices {
                        w.write_2rd(Point2::new(v.x, v.y));
                        if has_bulge { w.write_bd(v.bulge); }
                    }
                } else {
                    w.write_bl_u32(lp.edges.len() as u32);
                    for edge in &lp.edges {
                        match edge {
                            HatchEdge::Line { start, end } => {
                                w.write_rc(1);
                                w.write_2rd(*start);
                                w.write_2rd(*end);
                            }
                            HatchEdge::Arc { center, radius, start_angle, end_angle, ccw } => {
                                w.write_rc(2);
                                w.write_2rd(*center);
                                w.write_bd(*radius);
                                w.write_bd(*start_angle);
                                w.write_bd(*end_angle);
                                w.write_bit(*ccw);
                            }
                            HatchEdge::Ellipse { center, major_axis, minor_ratio, start_angle, end_angle, ccw } => {
                                w.write_rc(3);
                                w.write_2rd(*center);
                                w.write_2rd(*major_axis);
                                w.write_bd(*minor_ratio);
                                w.write_bd(*start_angle);
                                w.write_bd(*end_angle);
                                w.write_bit(*ccw);
                            }
                            HatchEdge::Spline { degree, rational, periodic, knots, control_points, weights, .. } => {
                                w.write_rc(4);
                                w.write_bl(*degree);
                                w.write_bit(*rational);
                                w.write_bit(*periodic);
                                w.write_bl_u32(knots.len() as u32);
                                w.write_bl_u32(control_points.len() as u32);
                                for &k in knots { w.write_bd(k); }
                                for (idx, &cp) in control_points.iter().enumerate() {
                                    w.write_2rd(cp);
                                    if *rational {
                                        w.write_bd(weights.get(idx).copied().unwrap_or(1.0));
                                    }
                                }
                            }
                        }
                    }
                }
                w.write_bl_u32(lp.source_handles.len() as u32);
                for &sh in &lp.source_handles { hw.write_handle(4, sh); }
            }
            w.write_bs(h.hatch_style);
            w.write_bs(h.pattern_type);
            if !h.is_solid {
                w.write_bd(h.pattern_angle);
                w.write_bd(h.pattern_scale);
                w.write_bit(h.double_hatch);
                w.write_bs_u16(h.pattern_lines.len() as u16);
                for pl in &h.pattern_lines {
                    w.write_bd(pl.angle);
                    w.write_2bd(pl.base_point);
                    w.write_2bd(pl.offset);
                    w.write_bs_u16(pl.dashes.len() as u16);
                    for &d in &pl.dashes { w.write_bd(d); }
                }
            }
            w.write_bd(h.pixel_size);
            w.write_bl_u32(h.seed_points.len() as u32);
            for &sp in &h.seed_points { w.write_2rd(sp); }
            class_num("HATCH")
        }
        EntityKind::Image(img) => { write_raster(img, &mut w, &mut hw); class_num("IMAGE") }
        EntityKind::Wipeout(img) => { write_raster(img, &mut w, &mut hw); class_num("WIPEOUT") }
        EntityKind::Table(tbl) => {
            w.write_3bd(tbl.insertion_point);
            w.write_3bd(tbl.direction.to_point3());
            w.write_3bd(tbl.normal.to_point3());
            w.write_bl_u32(tbl.num_rows as u32);
            w.write_bl_u32(tbl.num_cols as u32);
            for &rh in &tbl.row_heights { w.write_bd(rh); }
            for &cw in &tbl.col_widths { w.write_bd(cw); }
            w.write_bl_u32(tbl.cells.len() as u32);
            for c in &tbl.cells {
                w.write_bs(c.cell_type);
                write_str_to(ss_opt.as_deref_mut(), &mut w, &c.text);
            }
            hw.write_handle(5, tbl.table_style_handle);
            class_num("ACAD_TABLE")
        }
        EntityKind::MLeader(ml) => {
            w.write_bs(ml.class_version);
            w.write_bs(ml.leader_type);
            w.write_bs(ml.content_type);
            w.write_bd(ml.scale);
            w.write_bd(ml.arrow_size);
            w.write_3bd(ml.label_position);
            w.write_3bd(ml.base_point);
            w.write_3bd(ml.normal.to_point3());
            write_str_to(
                ss_opt.as_deref_mut(),
                &mut w,
                ml.mtext.as_ref().map(|m| m.text.as_str()).unwrap_or(""),
            );
            w.write_bl_u32(ml.branches.len() as u32);
            for br in &ml.branches {
                w.write_bl_u32(br.lines.len() as u32);
                for ln in &br.lines {
                    w.write_bl_u32(ln.vertices.len() as u32);
                    for &pt in &ln.vertices { w.write_3bd(pt); }
                }
            }
            hw.write_handle(5, ml.style_handle);
            class_num("MULTILEADER")
        }
        EntityKind::Mesh(m) => {
            w.write_bs(m.version);
            w.write_bit(m.blend_crease);
            w.write_bl(m.subdivision_levels);
            w.write_bl_u32(m.vertices.len() as u32);
            for &v in &m.vertices { w.write_3bd(v); }
            w.write_bl_u32(m.faces.len() as u32);
            for f in &m.faces {
                w.write_bl_u32(f.len() as u32);
                for &idx in f { w.write_bl_u32(idx); }
            }
            class_num("MESH")
        }
        EntityKind::Underlay(u) => {
            w.write_3bd(u.insertion_point);
            w.write_bd(u.scale.x);
            w.write_bd(u.scale.y);
            w.write_bd(u.scale.z);
            w.write_bd(u.rotation);
            w.write_3bd(u.extrusion.to_point3());
            w.write_rc(u.flags);
            w.write_rc(u.contrast);
            w.write_rc(u.fade);
            hw.write_handle(5, u.definition_handle);
            match u.kind {
                UnderlayKind::Pdf => class_num("PDFUNDERLAY"),
                UnderlayKind::Dwf => class_num("DWFUNDERLAY"),
                UnderlayKind::Dgn => class_num("DGNUNDERLAY"),
            }
        }
        EntityKind::ProxyEntity(p) => {
            for &rh in &p.references { hw.write_handle(4, rh); }
            if p.class_id >= 500 { p.class_id } else { 0x1F2 }
        }
    };

    let _ = ss_opt;
    (ot, w, ss, hw)
}

fn write_attr_common(
    a: &AttributeCommon,
    w: &mut BitWriter,
    mut ss: Option<&mut BitWriter>,
    hw: &mut BitWriter,
    is_attdef: bool,
    prompt: &str,
) {
    write_str_to(ss.as_deref_mut(), w, &a.value);
    write_str_to(ss.as_deref_mut(), w, &a.tag);
    w.write_2rd(a.insertion_point.xy());
    w.write_bd(a.insertion_point.z);
    if let Some(ap) = a.alignment_point {
        w.write_bit(true);
        w.write_2rd(ap.xy());
    } else {
        w.write_bit(false);
    }
    w.write_be(a.extrusion);
    w.write_bt(a.thickness);
    w.write_bd(a.oblique_angle);
    w.write_bd(a.rotation);
    w.write_bd(a.height);
    w.write_bd(a.width_factor);
    w.write_bs_u16(a.generation_flags);
    w.write_bs(a.h_align);
    w.write_bs(a.v_align);
    w.write_rc(a.flags);
    w.write_bs(a.field_length);
    if w.version >= CadVersion::R2007 {
        w.write_bit(a.lock_position);
    }
    if is_attdef {
        write_str_to(ss, w, prompt);
    }
    hw.write_handle(5, a.style_handle);
}

fn write_dimension(
    d: &DimensionEntity,
    w: &mut BitWriter,
    ss: Option<&mut BitWriter>,
    hw: &mut BitWriter,
) -> u16 {
    let c = &d.common;
    if w.version >= CadVersion::R2010 { w.write_rc(c.version); }
    w.write_3bd(c.extrusion.to_point3());
    w.write_2rd(c.text_midpoint.xy());
    w.write_bd(c.text_midpoint.z);
    w.write_rc(c.dim_type_flags);
    write_str_to(ss, w, &c.user_text);
    w.write_bd(c.text_rotation);
    w.write_bd(c.horizontal_direction);
    w.write_3bd(c.insertion_scale.to_point3());
    w.write_bd(0.0);
    if w.version >= CadVersion::R2000 {
        w.write_bs(c.attachment_point);
        w.write_bs(c.line_spacing_style);
        w.write_bd(c.line_spacing_factor);
        w.write_bd(c.actual_measurement);
    }
    w.write_3bd(c.definition_point);

    let ot = match &d.kind {
        DimensionKind::Ordinate { feature_location, leader_endpoint, is_x_type } => {
            w.write_3bd(*feature_location);
            w.write_3bd(*leader_endpoint);
            w.write_rc(u8::from(*is_x_type));
            0x14
        }
        DimensionKind::Rotated { ext_line1_start, ext_line2_start, rotation_angle, oblique_angle } => {
            w.write_3bd(*ext_line1_start);
            w.write_3bd(*ext_line2_start);
            w.write_bd(*rotation_angle);
            w.write_bd(*oblique_angle);
            0x15
        }
        DimensionKind::Aligned { ext_line1_start, ext_line2_start, oblique_angle } => {
            w.write_3bd(*ext_line1_start);
            w.write_3bd(*ext_line2_start);
            w.write_bd(*oblique_angle);
            0x16
        }
        DimensionKind::Angular3Point { ext_line1_start, ext_line2_start, vertex_point } => {
            w.write_3bd(*ext_line1_start);
            w.write_3bd(*ext_line2_start);
            w.write_3bd(*vertex_point);
            0x17
        }
        DimensionKind::Angular2Line { line1_start, line1_end, line2_start, arc_point } => {
            w.write_3bd(*line1_start);
            w.write_3bd(*line1_end);
            w.write_3bd(*line2_start);
            w.write_3bd(*arc_point);
            0x18
        }
        DimensionKind::Radius { chord_point, leader_length } => {
            w.write_3bd(*chord_point);
            w.write_bd(*leader_length);
            0x19
        }
        DimensionKind::Diameter { chord_point, leader_length } => {
            w.write_3bd(*chord_point);
            w.write_bd(*leader_length);
            0x1A
        }
        DimensionKind::ArcLength { ext_line1_start, ext_line2_start, arc_point } => {
            w.write_3bd(*ext_line1_start);
            w.write_3bd(*ext_line2_start);
            w.write_3bd(*arc_point);
            0x16
        }
    };
    hw.write_handle(5, c.style_handle);
    hw.write_handle(5, c.block_handle);
    ot
}

fn write_acis(a: &AcisEntityData, w: &mut BitWriter, hw: &mut BitWriter) {
    w.write_bit(a.empty);
    if !a.empty {
        w.write_bs(a.version);
        let payload = if a.format == Some(AcisFormat::Sab) && !a.sab_bytes.is_empty() {
            a.sab_bytes.clone()
        } else {
            a.sat_lines.join("\n").into_bytes()
        };
        if !payload.is_empty() {
            w.write_bl_u32(payload.len() as u32);
            w.write_bytes(&payload);
        }
        w.write_bl(0);
        if let Some(hh) = a.history_handle {
            hw.write_handle(4, hh);
        }
    }
}

fn write_raster(img: &RasterImageEntity, w: &mut BitWriter, hw: &mut BitWriter) {
    w.write_bl(img.class_version);
    w.write_3bd(img.insertion_point);
    w.write_3bd(img.u_vector.to_point3());
    w.write_3bd(img.v_vector.to_point3());
    w.write_2rd(img.image_size);
    w.write_bs_u16(img.display_flags);
    w.write_bit(img.clipping_enabled);
    w.write_rc(img.brightness as u8);
    w.write_rc(img.contrast as u8);
    w.write_rc(img.fade as u8);
    w.write_bs(img.clip_boundary_type);
    w.write_bl_u32(img.clip_vertices.len() as u32);
    for &v in &img.clip_vertices { w.write_2rd(v); }
    hw.write_handle(5, img.image_def_handle);
    hw.write_handle(4, img.reactor_handle);
}

#[allow(dead_code)]
fn _color_unused(_: Color) {}
