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
            | 0x4D
            | 0x4E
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
                let version = if ver >= CadVersion::R2010 { frame.main.read_rc()? } else { 0 };
                let prompt = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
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
            0x21 => {
                let position = frame.main.read_3bd()?;
                let size = frame.main.read_bd()?;
                let rotation = frame.main.read_bd()?;
                let width_factor = frame.main.read_bd()?;
                let oblique_angle = frame.main.read_bd()?;
                let thickness = frame.main.read_bd()?;
                let shape_index = frame.main.read_bs_u16()?;
                let extrusion = frame.main.read_3bd()?.to_vec3();
                let style_handle = read_opt_handle(frame, obj_h);
                EntityKind::Shape(ShapeEntity {
                    position,
                    size,
                    rotation,
                    width_factor,
                    oblique_angle,
                    thickness,
                    name: format!("#{shape_index}"),
                    style_handle,
                    extrusion,
                })
            }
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
            0x2E => {
                if ver <= CadVersion::R14 {
                    let _unk = frame.main.read_bs()?;
                    let _height = frame.main.read_bd()?;
                    let _dimscale = frame.main.read_bd()?;
                }
                let insertion_point = frame.main.read_3bd()?;
                let x_axis_dir = frame.main.read_3bd()?.to_vec3();
                let extrusion = frame.main.read_3bd()?.to_vec3();
                let text = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
                let style_handle = read_opt_handle(frame, obj_h);
                EntityKind::Tolerance(ToleranceEntity {
                    text,
                    insertion_point,
                    x_axis_dir,
                    extrusion,
                    style_name: "STANDARD".to_string(),
                    style_handle,
                })
            }
            0x2F => EntityKind::MLine(read_mline(frame, obj_h)?),
            0x4A => EntityKind::Ole2Frame(read_ole2frame(frame)?),
            0x4D => EntityKind::LwPolyline(read_lwpolyline(frame)?),
            0x4E => EntityKind::Hatch(read_hatch(frame, false)?),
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
    if ver <= CadVersion::R14 {
        let elev = frame.main.read_bd()?;
        let ins2d = frame.main.read_2rd()?;
        let insertion_point = ins2d.to_3d(elev);
        let align2d = frame.main.read_2rd()?;
        let extrusion = frame.main.read_3bd()?.to_vec3();
        let thickness = frame.main.read_bd()?;
        let oblique_angle = frame.main.read_bd()?;
        let rotation = frame.main.read_bd()?;
        let height = frame.main.read_bd()?;
        let width_factor = frame.main.read_bd()?;
        let value = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
        let generation_flags = frame.main.read_bs_u16()?;
        let h_align = frame.main.read_bs()?;
        let v_align = frame.main.read_bs()?;
        let style_handle = read_opt_handle(frame, obj_h);
        let alignment_point = if h_align != 0 || v_align != 0 || align2d != Point2::ZERO {
            Some(align2d.to_3d(elev))
        } else {
            None
        };
        return Ok(TextEntity {
            insertion_point,
            alignment_point,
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
        });
    }

    let r = &mut frame.main;
    let data_flags = r.read_rc()?;
    let elev = if (data_flags & 0x01) == 0 { r.read_rd()? } else { 0.0 };
    let ins2d = r.read_2rd()?;
    let insertion_point = ins2d.to_3d(elev);
    let align_pt = if (data_flags & 0x02) == 0 {
        Some(r.read_2dd(ins2d)?.to_3d(elev))
    } else {
        None
    };
    let extrusion = r.read_be()?;
    let thickness = r.read_bt()?;
    let oblique_angle = if (data_flags & 0x04) == 0 { r.read_rd()? } else { 0.0 };
    let rotation = if (data_flags & 0x08) == 0 { r.read_rd()? } else { 0.0 };
    let height = r.read_rd()?;
    let width_factor = if (data_flags & 0x10) == 0 { r.read_rd()? } else { 1.0 };
    let value = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
    let r = &mut frame.main;
    let generation_flags = if (data_flags & 0x20) == 0 { r.read_bs_u16()? } else { 0 };
    let h_align = if (data_flags & 0x40) == 0 { r.read_bs()? } else { 0 };
    let v_align = if (data_flags & 0x80) == 0 { r.read_bs()? } else { 0 };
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
    let t = read_text(frame)?;
    let _att_ver = if ver >= CadVersion::R2010 { frame.main.read_rc()? } else { 0 };
    let attr_type = if ver >= CadVersion::R2018 { frame.main.read_rc()? } else { 1 };
    let mtext = if attr_type == 2 || attr_type == 4 {
        let _ = read_entity_common(frame)?;
        let mt = read_mtext_body(frame, obj_h)?;
        let data_size = frame.main.read_bs()?;
        if data_size > 0 {
            let _ = frame.main.read_bytes(data_size as usize)?;
            let _ = read_opt_handle(frame, obj_h);
            let _ = frame.main.read_bs()?;
        }
        Some(Box::new(mt))
    } else {
        None
    };
    let tag = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
    let field_length = frame.main.read_bs()?;
    let flags = frame.main.read_rc()?;
    let lock_position = if ver >= CadVersion::R2007 { frame.main.read_bit()? } else { false };

    Ok(AttributeCommon {
        handle: obj_h,
        insertion_point: t.insertion_point,
        alignment_point: t.alignment_point,
        height: t.height,
        value: t.value,
        tag,
        flags,
        field_length,
        rotation: t.rotation,
        oblique_angle: t.oblique_angle,
        width_factor: t.width_factor,
        thickness: t.thickness,
        extrusion: t.extrusion,
        generation_flags: t.generation_flags,
        h_align: t.h_align,
        v_align: t.v_align,
        style_name: t.style_name,
        style_handle: t.style_handle,
        lock_position,
        mtext,
    })
}

fn read_insert(frame: &mut ParsedObjectFrame<'_>, is_minsert: bool) -> Result<InsertEntity> {
    let ver = frame.main.version;
    let obj_h = frame.handle;
    let r = &mut frame.main;
    let position = r.read_3bd()?;
    let scale = if ver <= CadVersion::R14 {
        Vec3::new(r.read_bd()?, r.read_bd()?, r.read_bd()?)
    } else {
        match r.read_bb()? {
            0 => {
                let sx = r.read_rd()?;
                Vec3::new(sx, r.read_dd(sx)?, r.read_dd(sx)?)
            }
            1 => Vec3::new(1.0, r.read_dd(1.0)?, r.read_dd(1.0)?),
            2 => {
                let s = r.read_rd()?;
                Vec3::new(s, s, s)
            }
            _ => Vec3::new(1.0, 1.0, 1.0),
        }
    };
    let rotation = r.read_bd()?;
    let extrusion = r.read_3bd()?.to_vec3();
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
    let seqend_handle = if has_attribs && frame.handles.remaining_bits() >= 8 {
        if ver <= CadVersion::R2000 {
            let _ = read_opt_handle(frame, obj_h);
            let _ = read_opt_handle(frame, obj_h);
        } else {
            for _ in 0..attr_count.min(100_000) {
                if frame.handles.remaining_bits() < 8 {
                    break;
                }
                let _ = read_opt_handle(frame, obj_h);
            }
        }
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
    let ver = frame.main.version;
    let r = &mut frame.main;
    let mut scenario = r.read_bl()?;
    let mut flags = 8i32;
    if ver >= CadVersion::R2013 {
        let flags1 = r.read_bl()?;
        let knot_param = r.read_bl()?;
        scenario = if knot_param == 15 || (flags1 & 8) == 0 { 1 } else { 2 };
        if (flags1 & 4) != 0 {
            flags |= 1;
        }
    }
    let degree = r.read_bl()?;
    let mut sp = SplineEntity {
        degree,
        ..Default::default()
    };

    if scenario == 2 {
        sp.flags = flags;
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
        if closed { flags |= 1; }
        if periodic { flags |= 2; }
        if rational { flags |= 4; }
        sp.flags = flags;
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
    let mut has_derived = false;

    for _ in 0..num_loops {
        let flags = frame.main.read_bl()?;
        if (flags & 4) != 0 {
            has_derived = true;
        }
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
                        let mut fit_points = Vec::new();
                        let mut start_tangent = None;
                        let mut end_tangent = None;
                        if ver >= CadVersion::R2010 {
                            let n_fit = (frame.main.read_bl_u32()? as usize).min(100_000);
                            if n_fit > 0 {
                                fit_points.reserve(n_fit);
                                for _ in 0..n_fit {
                                    fit_points.push(frame.main.read_2rd()?);
                                }
                                start_tangent = Some(frame.main.read_2rd()?);
                                end_tangent = Some(frame.main.read_2rd()?);
                            }
                        }
                        lp.edges.push(HatchEdge::Spline {
                            degree,
                            rational,
                            periodic,
                            knots,
                            control_points: ctrl,
                            weights,
                            fit_points,
                            start_tangent,
                            end_tangent,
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
    let pixel_size = if has_derived { frame.main.read_bd()? } else { 0.0 };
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
    let mid2 = frame.main.read_2rd()?;
    let elev = frame.main.read_bd()?;
    let text_midpoint = mid2.to_3d(elev);
    let flags1 = frame.main.read_rc()?;
    let user_text = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
    let r = &mut frame.main;
    let text_rotation = r.read_bd()?;
    let horizontal_direction = r.read_bd()?;
    let insertion_scale = r.read_3bd()?.to_vec3();
    let _ins_rot = r.read_bd()?;
    let attachment_point = if ver >= CadVersion::R2000 { r.read_bs()? } else { 5 };
    let line_spacing_style = if ver >= CadVersion::R2000 { r.read_bs()? } else { 1 };
    let line_spacing_factor = if ver >= CadVersion::R2000 { r.read_bd()? } else { 1.0 };
    let actual_measurement = if ver >= CadVersion::R2000 { r.read_bd()? } else { 0.0 };
    let (flip_arrow1, flip_arrow2) = if ver >= CadVersion::R2007 {
        let _unk = r.read_bit()?;
        (r.read_bit()?, r.read_bit()?)
    } else {
        (false, false)
    };
    let pt12 = r.read_2rd()?;
    let insertion_point = pt12.to_3d(elev);
    let user_pos_bit = if (flags1 & 1) == 0 { 128u8 } else { 0u8 };

    let (definition_point, kind, type_flag) = match ot {
        0x14 => {
            let def_pt = r.read_3bd()?;
            let p13 = r.read_3bd()?;
            let p14 = r.read_3bd()?;
            let is_x = (r.read_rc()? & 1) != 0;
            (
                def_pt,
                DimensionKind::Ordinate {
                    feature_location: p13,
                    leader_endpoint: p14,
                    is_x_type: is_x,
                },
                6u8 | if is_x { 64 } else { 0 } | user_pos_bit,
            )
        }
        0x15 => {
            let p13 = r.read_3bd()?;
            let p14 = r.read_3bd()?;
            let def_pt = r.read_3bd()?;
            let obl = r.read_bd()?;
            let rot = r.read_bd()?;
            (
                def_pt,
                DimensionKind::Rotated {
                    ext_line1_start: p13,
                    ext_line2_start: p14,
                    rotation_angle: rot,
                    oblique_angle: obl,
                },
                user_pos_bit,
            )
        }
        0x16 => {
            let p13 = r.read_3bd()?;
            let p14 = r.read_3bd()?;
            let def_pt = r.read_3bd()?;
            let obl = r.read_bd()?;
            (
                def_pt,
                DimensionKind::Aligned {
                    ext_line1_start: p13,
                    ext_line2_start: p14,
                    oblique_angle: obl,
                },
                1u8 | user_pos_bit,
            )
        }
        0x17 => {
            let def_pt = r.read_3bd()?;
            let p13 = r.read_3bd()?;
            let p14 = r.read_3bd()?;
            let p15 = r.read_3bd()?;
            (
                def_pt,
                DimensionKind::Angular3Point {
                    ext_line1_start: p13,
                    ext_line2_start: p14,
                    vertex_point: p15,
                },
                5u8 | user_pos_bit,
            )
        }
        0x18 => {
            let arc2 = r.read_2rd()?;
            let p13 = r.read_3bd()?;
            let p14 = r.read_3bd()?;
            let p15 = r.read_3bd()?;
            let def_pt = r.read_3bd()?;
            (
                def_pt,
                DimensionKind::Angular2Line {
                    line1_start: p13,
                    line1_end: p14,
                    line2_start: p15,
                    arc_point: arc2.to_3d(elev),
                },
                2u8 | user_pos_bit,
            )
        }
        0x19 => {
            let def_pt = r.read_3bd()?;
            let chord = r.read_3bd()?;
            let llen = r.read_bd()?;
            (
                def_pt,
                DimensionKind::Radius {
                    chord_point: chord,
                    leader_length: llen,
                },
                4u8 | user_pos_bit,
            )
        }
        _ => {
            let chord = r.read_3bd()?;
            let def_pt = r.read_3bd()?;
            let llen = r.read_bd()?;
            (
                def_pt,
                DimensionKind::Diameter {
                    chord_point: chord,
                    leader_length: llen,
                },
                3u8 | user_pos_bit,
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
            insertion_point,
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
            insertion_scale,
            flip_arrow1,
            flip_arrow2,
            ..Default::default()
        },
        kind,
    })
}

fn read_mtext(frame: &mut ParsedObjectFrame<'_>, obj_h: Handle) -> Result<MTextEntity> {
    read_mtext_body(frame, obj_h)
}

fn read_mtext_body(frame: &mut ParsedObjectFrame<'_>, obj_h: Handle) -> Result<MTextEntity> {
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
    let style_handle = read_opt_handle(frame, obj_h);
    let (line_spacing_style, line_spacing_factor) = if ver >= CadVersion::R2000 {
        let s = frame.main.read_bs()?;
        let f = frame.main.read_bd()?;
        let _unknown_bit = frame.main.read_bit()?;
        (s, f)
    } else {
        (1, 1.0)
    };
    let mut background_fill = 0i32;
    let mut background_color = None;
    let mut background_scale = 1.5;
    let mut background_transparency = 0i32;
    if ver >= CadVersion::R2004 {
        background_fill = frame.main.read_bl()?;
        if (background_fill & 1) != 0
            || (ver >= CadVersion::R2018 && (background_fill & 0x10) != 0)
        {
            background_scale = frame.main.read_bd()?;
            background_color = Some(frame.main.read_cmc(frame.strings.as_mut())?);
            let tr = frame.main.read_bl()?;
            if (0..=90).contains(&tr) {
                background_transparency = tr;
            }
        }
    }
    let mut column_type = 0i16;
    let mut column_count = 0i16;
    let mut column_width = 0.0;
    let mut column_gutter = 0.0;
    let mut column_auto_height = true;
    let mut column_flow_reversed = false;
    if ver >= CadVersion::R2018 {
        let not_annotative = frame.main.read_bit()?;
        if not_annotative {
            let _ver = frame.main.read_bs()?;
            let _def_flag = frame.main.read_bit()?;
            let _app_h = read_opt_handle(frame, Handle::NULL);
            let _att = frame.main.read_bl()?;
            let _xdir = frame.main.read_3bd()?;
            let _ins = frame.main.read_3bd()?;
            let _rw = frame.main.read_bd()?;
            let _rh = frame.main.read_bd()?;
            let _ew = frame.main.read_bd()?;
            let _eh = frame.main.read_bd()?;
            column_type = frame.main.read_bs()?;
            if column_type != 0 {
                let count = frame.main.read_bl()?;
                column_count = count.clamp(0, i32::from(i16::MAX)) as i16;
                column_width = frame.main.read_bd()?;
                column_gutter = frame.main.read_bd()?;
                column_auto_height = frame.main.read_bit()?;
                column_flow_reversed = frame.main.read_bit()?;
                if !column_auto_height && column_type == 2 && count > 0 {
                    for _ in 0..(count as usize).min(1000) {
                        let _ = frame.main.read_bd()?;
                    }
                }
            }
        }
    }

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
        background_fill,
        background_color,
        background_scale,
        background_transparency,
        column_type,
        column_count,
        column_flow_reversed,
        column_auto_height,
        column_width,
        column_gutter,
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
        let position = r.read_3bd()?;
        let direction = r.read_3bd()?.to_vec3();
        let miter_direction = r.read_3bd()?.to_vec3();
        let mut element_params = Vec::with_capacity(usize::from(num_lines_in_style));
        let mut element_area_fills = Vec::with_capacity(usize::from(num_lines_in_style));
        for _ in 0..usize::from(num_lines_in_style) {
            let n_seg = (r.read_bs_u16()? as usize).min(1024);
            let mut segs = Vec::with_capacity(n_seg);
            for _ in 0..n_seg {
                segs.push(r.read_bd()?);
            }
            let n_fill = (r.read_bs_u16()? as usize).min(1024);
            let mut fills = Vec::with_capacity(n_fill);
            for _ in 0..n_fill {
                fills.push(r.read_bd()?);
            }
            element_params.push(segs);
            element_area_fills.push(fills);
        }
        vertices.push(MLineVertex {
            position,
            direction,
            miter_direction,
            element_params,
            element_area_fills,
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
    let ver = frame.main.version;
    let obj_h = frame.handle;
    let center = frame.main.read_3bd()?;
    let width = frame.main.read_bd()?;
    let height = frame.main.read_bd()?;

    let mut vp = ViewportEntity {
        center,
        width,
        height,
        ..Default::default()
    };

    let mut frozen_count = 0usize;
    if ver >= CadVersion::R2000 {
        vp.view_target = frame.main.read_3bd()?;
        vp.view_dir = frame.main.read_3bd()?.to_vec3();
        vp.twist_angle = frame.main.read_bd()?;
        vp.view_height = frame.main.read_bd()?;
        vp.lens_length = frame.main.read_bd()?;
        vp.front_clip = frame.main.read_bd()?;
        vp.back_clip = frame.main.read_bd()?;
        vp.snap_angle = frame.main.read_bd()?;
        vp.view_center = frame.main.read_2rd()?;
        vp.snap_base = frame.main.read_2rd()?;
        vp.snap_spacing = frame.main.read_2rd()?;
        vp.grid_spacing = frame.main.read_2rd()?;
        vp.circle_zoom = frame.main.read_bs()?;
    }
    if ver >= CadVersion::R2007 {
        let _grid_major = frame.main.read_bs()?;
    }
    if ver >= CadVersion::R2000 {
        frozen_count = (frame.main.read_bl_u32()? as usize).min(100_000);
        vp.flags = frame.main.read_bl_u32()?;
        if vp.flags != 0 {
            vp.status = 1;
        }
        vp.plotstyle_sheet = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
        vp.render_mode = frame.main.read_rc()?;
        let _ucs_at_origin = frame.main.read_bit()?;
        vp.ucs_per_viewport = frame.main.read_bit()?;
        vp.ucs_origin = frame.main.read_3bd()?;
        vp.ucs_xdir = frame.main.read_3bd()?.to_vec3();
        vp.ucs_ydir = frame.main.read_3bd()?.to_vec3();
        vp.ucs_elevation = frame.main.read_bd()?;
        vp.ucs_ortho_type = frame.main.read_bs()?;
    }
    if ver >= CadVersion::R2004 {
        vp.shade_plot_mode = frame.main.read_bs()?;
    }
    if ver >= CadVersion::R2007 {
        vp.default_lighting = frame.main.read_bit()?;
        vp.default_lighting_type = frame.main.read_rc()?;
        vp.brightness = frame.main.read_bd()?;
        vp.contrast = frame.main.read_bd()?;
        vp.ambient_color = frame.main.read_cmc(frame.strings.as_mut())?;
    }

    if ver <= CadVersion::R14 {
        let _vp_ent_hdr = read_opt_handle(frame, obj_h);
    } else {
        vp.frozen_layers.reserve(frozen_count);
        for _ in 0..frozen_count {
            if frame.handles.remaining_bits() < 8 {
                break;
            }
            vp.frozen_layers.push(read_opt_handle(frame, obj_h));
        }
        vp.clip_boundary_handle = read_opt_handle(frame, obj_h);
        if ver == CadVersion::R2000 {
            let _vp_ent_hdr = read_opt_handle(frame, obj_h);
        }
        vp.ucs_handle = read_opt_handle(frame, obj_h);
        vp.ucs_base_handle = read_opt_handle(frame, obj_h);
        if ver >= CadVersion::R2007 {
            vp.background_handle = read_opt_handle(frame, obj_h);
            vp.visualstyle_handle = read_opt_handle(frame, obj_h);
            let _shadeplot_h = read_opt_handle(frame, obj_h);
            vp.sun_handle = read_opt_handle(frame, obj_h);
        }
    }

    Ok(vp)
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
    let ver = frame.main.version;
    let obj_h = frame.handle;
    let ins = read_insert(frame, false)?;
    let mut tbl = TableEntity {
        insertion_point: ins.position,
        normal: ins.extrusion,
        block_handle: ins.block_handle,
        ..Default::default()
    };
    if ver < CadVersion::R2010 && frame.main.remaining_bits() >= 32 {
        let _value_flag = frame.main.read_bs()?;
        tbl.direction = frame.main.read_3bd()?.to_vec3();
        let ncols = (frame.main.read_bl_u32()? as usize).min(10_000);
        let nrows = (frame.main.read_bl_u32()? as usize).min(10_000);
        tbl.num_cols = ncols;
        tbl.num_rows = nrows;
        for _ in 0..ncols {
            tbl.col_widths.push(frame.main.read_bd()?);
        }
        for _ in 0..nrows {
            tbl.row_heights.push(frame.main.read_bd()?);
        }
        tbl.table_style_handle = read_opt_handle(frame, obj_h);
    }
    Ok(tbl)
}

fn read_mleader_line(frame: &mut ParsedObjectFrame<'_>, obj_h: Handle, line_index: i32) -> Result<MLeaderLine> {
    let ver = frame.main.version;
    let n_pts = (frame.main.read_bl_u32()? as usize).min(100_000);
    let mut vertices = Vec::with_capacity(n_pts);
    for _ in 0..n_pts {
        vertices.push(frame.main.read_3bd()?);
    }
    let n_breaks = (frame.main.read_bl_u32()? as usize).min(10_000);
    for _ in 0..n_breaks {
        let _seg_idx = frame.main.read_bl()?;
        let n_pairs = (frame.main.read_bl_u32()? as usize).min(10_000);
        for _ in 0..n_pairs {
            let _ = frame.main.read_3bd()?;
            let _ = frame.main.read_3bd()?;
        }
    }
    let idx = frame.main.read_bl()?;
    if ver >= CadVersion::R2010 {
        let _path_type = frame.main.read_bs()?;
        let _col = frame.main.read_cmc(frame.strings.as_mut())?;
        let _lt_h = read_opt_handle(frame, obj_h);
        let _lw = frame.main.read_bl()?;
        let _arrow_sz = frame.main.read_bd()?;
        let _arrow_h = read_opt_handle(frame, obj_h);
        let _override_fl = frame.main.read_bl()?;
    }
    Ok(MLeaderLine {
        vertices,
        line_index: if idx >= 0 { idx } else { line_index },
    })
}

fn read_mleader_root(frame: &mut ParsedObjectFrame<'_>, obj_h: Handle) -> Result<MLeaderBranch> {
    let ver = frame.main.version;
    let has_last_leader_line = frame.main.read_bit()?;
    let has_dogleg_vector = frame.main.read_bit()?;
    let last_leader_line_point = frame.main.read_3bd()?;
    let dogleg_vector = frame.main.read_3bd()?.to_vec3();
    let n_breaks = (frame.main.read_bl_u32()? as usize).min(10_000);
    for _ in 0..n_breaks {
        let _ = frame.main.read_3bd()?;
        let _ = frame.main.read_3bd()?;
    }
    let leader_index = frame.main.read_bl()?;
    let dogleg_length = frame.main.read_bd()?;
    let n_lines = (frame.main.read_bl_u32()? as usize).min(10_000);
    let mut lines = Vec::with_capacity(n_lines);
    for li in 0..n_lines {
        lines.push(read_mleader_line(frame, obj_h, li as i32)?);
    }
    if ver >= CadVersion::R2010 {
        let _attach_dir = frame.main.read_bs()?;
    }
    Ok(MLeaderBranch {
        has_last_leader_line,
        has_dogleg_vector,
        last_leader_line_point,
        dogleg_vector,
        dogleg_length,
        leader_index,
        lines,
    })
}

fn read_mleader(frame: &mut ParsedObjectFrame<'_>) -> Result<MLeaderEntity> {
    let ver = frame.main.version;
    let obj_h = frame.handle;
    let class_version = if ver >= CadVersion::R2010 {
        frame.main.read_bs()?
    } else {
        2
    };

    // Inline MultiLeaderAnnotContext
    let n_roots = (frame.main.read_bl_u32()? as usize).min(1024);
    let mut branches = Vec::with_capacity(n_roots);
    for _ in 0..n_roots {
        branches.push(read_mleader_root(frame, obj_h)?);
    }
    let annot_scale = frame.main.read_bd()?;
    let base_point = frame.main.read_3bd()?;
    let annot_text_height = frame.main.read_bd()?;
    let annot_arrow_size = frame.main.read_bd()?;
    let _landing_gap = frame.main.read_bd()?;
    let _left_att = frame.main.read_bs()?;
    let _right_att = frame.main.read_bs()?;
    let _text_align = frame.main.read_bs()?;
    let _blk_conn = frame.main.read_bs()?;

    let mut mtext = None;
    let mut block = None;
    if frame.main.read_bit()? {
        let text = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
        let _text_normal = frame.main.read_3bd()?;
        let t_style_h = read_opt_handle(frame, obj_h);
        let location = frame.main.read_3bd()?;
        let direction = frame.main.read_3bd()?.to_vec3();
        let rotation = frame.main.read_bd()?;
        let width = frame.main.read_bd()?;
        let _b_height = frame.main.read_bd()?;
        let line_spacing_factor = frame.main.read_bd()?;
        let line_spacing_style = frame.main.read_bs()?;
        let color = frame.main.read_cmc(frame.strings.as_mut())?;
        let alignment = frame.main.read_bs()?;
        let flow_direction = frame.main.read_bs()?;
        let _bg_color = frame.main.read_cmc(frame.strings.as_mut())?;
        let _bg_scale = frame.main.read_bd()?;
        let _bg_transp = frame.main.read_bl()?;
        let _bg_en = frame.main.read_bit()?;
        let _bg_mask = frame.main.read_bit()?;
        let _col_type = frame.main.read_bs()?;
        let _auto_h = frame.main.read_bit()?;
        let _col_w = frame.main.read_bd()?;
        let _col_g = frame.main.read_bd()?;
        let _col_rev = frame.main.read_bit()?;
        let n_col_sz = (frame.main.read_bl_u32()? as usize).min(1000);
        for _ in 0..n_col_sz {
            let _ = frame.main.read_bd()?;
        }
        let _word_break = frame.main.read_bit()?;
        let _unk = frame.main.read_bit()?;
        mtext = Some(MLeaderText {
            text,
            direction,
            location,
            rotation,
            width,
            height: annot_text_height,
            line_spacing_factor,
            line_spacing_style,
            color,
            alignment,
            flow_direction,
            style_handle: t_style_h,
        });
    } else if frame.main.read_bit()? {
        let block_handle = read_opt_handle(frame, obj_h);
        let normal = frame.main.read_3bd()?.to_vec3();
        let location = frame.main.read_3bd()?;
        let scale = frame.main.read_3bd()?.to_vec3();
        let rotation = frame.main.read_bd()?;
        let color = frame.main.read_cmc(frame.strings.as_mut())?;
        for _ in 0..16 {
            let _ = frame.main.read_bd()?;
        }
        block = Some(MLeaderBlock {
            block_handle,
            normal,
            location,
            scale,
            rotation,
            color,
        });
    }

    let label_position = frame.main.read_3bd()?;
    let x_axis_dir = frame.main.read_3bd()?.to_vec3();
    let _base_vert = frame.main.read_3bd()?;
    let _norm_rev = frame.main.read_bit()?;
    if ver >= CadVersion::R2010 {
        let _top_att = frame.main.read_bs()?;
        let _bot_att = frame.main.read_bs()?;
    }

    // Common MultiLeader data
    let style_handle = read_opt_handle(frame, obj_h);
    let _override_flags = frame.main.read_bl()?;
    let leader_type = frame.main.read_bs()?;
    let line_color = frame.main.read_cmc(frame.strings.as_mut())?;
    let linetype_handle = read_opt_handle(frame, obj_h);
    let lw_raw = frame.main.read_bl()?;
    let has_landing = frame.main.read_bit()?;
    let has_dogleg = frame.main.read_bit()?;
    let dogleg_length = frame.main.read_bd()?;
    let arrow_head_handle = read_opt_handle(frame, obj_h);
    let arrow_size = frame.main.read_bd()?;
    let content_type = frame.main.read_bs()?;
    let _mtext_style_h = read_opt_handle(frame, obj_h);
    let _l_att = frame.main.read_bs()?;
    let _r_att = frame.main.read_bs()?;
    let _t_ang = frame.main.read_bs()?;
    let _t_align = frame.main.read_bs()?;
    let _t_color = frame.main.read_cmc(frame.strings.as_mut())?;
    let _t_frame = frame.main.read_bit()?;
    let _blk_content_h = read_opt_handle(frame, obj_h);
    let _blk_color = frame.main.read_cmc(frame.strings.as_mut())?;
    let _blk_scale = frame.main.read_3bd()?;
    let _blk_rot = frame.main.read_bd()?;
    let _blk_conn = frame.main.read_bs()?;
    let _annot_sc = frame.main.read_bit()?;
    if ver <= CadVersion::R2007 {
        let n_arrows = (frame.main.read_bl_u32()? as usize).min(10_000);
        for _ in 0..n_arrows {
            let _is_def = frame.main.read_bit()?;
            let _ah = read_opt_handle(frame, obj_h);
        }
    }
    let n_labels = (frame.main.read_bl_u32()? as usize).min(10_000);
    for _ in 0..n_labels {
        let _att_h = read_opt_handle(frame, obj_h);
        let _lbl_txt = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
        let _lbl_idx = frame.main.read_bs()?;
        let _lbl_w = frame.main.read_bd()?;
    }
    let _dir_neg = frame.main.read_bit()?;
    let _align_ipe = frame.main.read_bs()?;
    let _att_pt = frame.main.read_bs()?;
    let scale = frame.main.read_bd()?;
    if ver >= CadVersion::R2010 {
        let _ = frame.main.read_bs()?;
        let _ = frame.main.read_bs()?;
        let _ = frame.main.read_bs()?;
    }
    if ver >= CadVersion::R2013 {
        let _ = frame.main.read_bit()?;
    }

    Ok(MLeaderEntity {
        class_version,
        style_handle,
        content_type,
        leader_type,
        line_color,
        linetype_handle,
        lineweight: crust_core::style::LineWeight::from_dxf_i16(lw_raw as i16),
        has_landing,
        has_dogleg,
        dogleg_length,
        arrow_head_handle,
        arrow_size: if arrow_size > 0.0 { arrow_size } else { annot_arrow_size },
        scale: if scale > 0.0 { scale } else { annot_scale },
        label_position,
        normal: Vec3::Z_AXIS,
        x_axis_dir,
        base_point,
        mtext,
        block,
        branches,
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
    let face_list_len = (r.read_bl_u32()? as usize).min(4_000_000);
    let mut faces = Vec::new();
    let mut consumed = 0usize;
    while consumed < face_list_len {
        let k = (r.read_bl_u32()? as usize).min(1024);
        consumed += 1 + k;
        let mut face = Vec::with_capacity(k);
        for _ in 0..k { face.push(r.read_bl_u32()?); }
        faces.push(face);
    }
    let n_edges = (r.read_bl_u32()? as usize).min(2_000_000);
    let mut edges = Vec::with_capacity(n_edges);
    for _ in 0..n_edges {
        let a = r.read_bl_u32()?;
        let b = r.read_bl_u32()?;
        edges.push((a, b, None));
    }
    let n_crease = (r.read_bl_u32()? as usize).min(2_000_000);
    for idx in 0..n_crease {
        let c = r.read_bd()?;
        if idx < edges.len() {
            edges[idx].2 = Some(c);
        }
    }
    if r.remaining_bits() >= 32 {
        let _unk = r.read_bl()?;
    }
    Ok(SubDMeshEntity {
        version,
        blend_crease,
        subdivision_levels,
        vertices,
        faces,
        edges,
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
            write_common_text_data(t, &mut w, ss_opt.as_deref_mut(), &mut hw);
            0x01
        }
        EntityKind::Attrib(a) => {
            write_attr_common(&a.attr, &mut w, ss_opt.as_deref_mut(), &mut hw);
            0x02
        }
        EntityKind::Attdef(a) => {
            write_attr_common(&a.attr, &mut w, ss_opt.as_deref_mut(), &mut hw);
            if version >= CadVersion::R2010 { w.write_rc(a.version); }
            write_str_to(ss_opt.as_deref_mut(), &mut w, &a.prompt);
            0x03
        }
        EntityKind::Insert(ins) => {
            w.write_3bd(ins.position);
            if version <= CadVersion::R14 {
                w.write_bd(ins.scale.x);
                w.write_bd(ins.scale.y);
                w.write_bd(ins.scale.z);
            } else {
                let eps = 1e-12;
                let one_x = (ins.scale.x - 1.0).abs() < eps;
                let eq_xy = (ins.scale.y - ins.scale.x).abs() < eps;
                let eq_xz = (ins.scale.z - ins.scale.x).abs() < eps;
                if one_x && eq_xy && eq_xz {
                    w.write_bb(3);
                } else if eq_xy && eq_xz {
                    w.write_bb(2);
                    w.write_rd(ins.scale.x);
                } else if one_x {
                    w.write_bb(1);
                    w.write_dd(ins.scale.y, 1.0);
                    w.write_dd(ins.scale.z, 1.0);
                } else {
                    w.write_bb(0);
                    w.write_rd(ins.scale.x);
                    w.write_dd(ins.scale.y, ins.scale.x);
                    w.write_dd(ins.scale.z, ins.scale.x);
                }
            }
            w.write_bd(ins.rotation);
            w.write_3bd(ins.extrusion.to_point3());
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
                if version <= CadVersion::R2000 {
                    hw.write_handle(4, ins.attribs[0].common.handle);
                    hw.write_handle(4, ins.attribs[ins.attribs.len() - 1].common.handle);
                } else {
                    for att in &ins.attribs {
                        hw.write_handle(3, att.common.handle);
                    }
                }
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
            let shape_idx = s
                .name
                .strip_prefix('#')
                .and_then(|n| n.parse::<u16>().ok())
                .unwrap_or(1);
            w.write_bs_u16(shape_idx);
            w.write_3bd(s.extrusion.to_point3());
            hw.write_handle(5, s.style_handle);
            0x21
        }
        EntityKind::Viewport(vp) => {
            w.write_3bd(vp.center);
            w.write_bd(vp.width);
            w.write_bd(vp.height);
            if version >= CadVersion::R2000 {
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
            }
            if version >= CadVersion::R2007 {
                w.write_bs(5);
            }
            if version >= CadVersion::R2000 {
                w.write_bl_u32(vp.frozen_layers.len() as u32);
                w.write_bl_u32(vp.flags);
                write_str_to(ss_opt.as_deref_mut(), &mut w, &vp.plotstyle_sheet);
                w.write_rc(vp.render_mode);
                w.write_bit(false);
                w.write_bit(vp.ucs_per_viewport);
                w.write_3bd(vp.ucs_origin);
                w.write_3bd(vp.ucs_xdir.to_point3());
                w.write_3bd(vp.ucs_ydir.to_point3());
                w.write_bd(vp.ucs_elevation);
                w.write_bs(vp.ucs_ortho_type);
            }
            if version >= CadVersion::R2004 {
                w.write_bs(vp.shade_plot_mode);
            }
            if version >= CadVersion::R2007 {
                w.write_bit(vp.default_lighting);
                w.write_rc(vp.default_lighting_type);
                w.write_bd(vp.brightness);
                w.write_bd(vp.contrast);
                w.write_cmc(&vp.ambient_color, ss_opt.as_deref_mut());
            }
            if version <= CadVersion::R14 {
                hw.write_handle(5, Handle::NULL);
            } else {
                for &fh in &vp.frozen_layers {
                    hw.write_handle(if version <= CadVersion::R2000 { 5 } else { 4 }, fh);
                }
                hw.write_handle(4, vp.clip_boundary_handle);
                if version == CadVersion::R2000 {
                    hw.write_handle(5, Handle::NULL);
                }
                hw.write_handle(5, vp.ucs_handle);
                hw.write_handle(5, vp.ucs_base_handle);
                if version >= CadVersion::R2007 {
                    hw.write_handle(4, vp.background_handle);
                    hw.write_handle(5, vp.visualstyle_handle);
                    hw.write_handle(4, Handle::NULL);
                    hw.write_handle(3, vp.sun_handle);
                }
            }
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
            if version >= CadVersion::R2013 {
                let mut flags1 = if sp.is_closed() { 4 } else { 0 };
                if scenario == 2 { flags1 |= 1 | 8; }
                w.write_bl(flags1);
                w.write_bl(if scenario == 2 { 0 } else { 15 });
            }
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
            write_mtext_body(m, &mut w, ss_opt.as_deref_mut(), &mut hw);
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
            if version <= CadVersion::R14 {
                w.write_bs(0);
                w.write_bd(0.0);
                w.write_bd(1.0);
            }
            w.write_3bd(t.insertion_point);
            w.write_3bd(t.x_axis_dir.to_point3());
            w.write_3bd(t.extrusion.to_point3());
            write_str_to(ss_opt.as_deref_mut(), &mut w, &t.text);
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
                for j in 0..usize::from(m.num_lines_in_style) {
                    let segs = v.element_params.get(j).map(Vec::as_slice).unwrap_or(&[]);
                    w.write_bs_u16(segs.len() as u16);
                    for &p in segs { w.write_bd(p); }
                    let fills = v.element_area_fills.get(j).map(Vec::as_slice).unwrap_or(&[]);
                    w.write_bs_u16(fills.len() as u16);
                    for &f in fills { w.write_bd(f); }
                }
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
                            HatchEdge::Spline { degree, rational, periodic, knots, control_points, weights, fit_points, start_tangent, end_tangent } => {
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
                                if version >= CadVersion::R2010 {
                                    w.write_bl_u32(fit_points.len() as u32);
                                    if !fit_points.is_empty() {
                                        for &fp in fit_points {
                                            w.write_2rd(fp);
                                        }
                                        w.write_2rd(start_tangent.unwrap_or(Point2::ZERO));
                                        w.write_2rd(end_tangent.unwrap_or(Point2::ZERO));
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
            if h.loops.iter().any(|lp| (lp.flags & 4) != 0) {
                w.write_bd(h.pixel_size);
            }
            w.write_bl_u32(h.seed_points.len() as u32);
            for &sp in &h.seed_points { w.write_2rd(sp); }
            class_num("HATCH")
        }
        EntityKind::Image(img) => { write_raster(img, &mut w, &mut hw); class_num("IMAGE") }
        EntityKind::Wipeout(img) => { write_raster(img, &mut w, &mut hw); class_num("WIPEOUT") }
        EntityKind::Table(tbl) => {
            w.write_3bd(tbl.insertion_point);
            if version <= CadVersion::R14 {
                w.write_bd(1.0);
                w.write_bd(1.0);
                w.write_bd(1.0);
            } else {
                w.write_bb(3);
            }
            w.write_bd(0.0);
            w.write_3bd(tbl.normal.to_point3());
            w.write_bit(false);
            hw.write_handle(5, tbl.block_handle);
            if version < CadVersion::R2010 {
                w.write_bs(0x06);
                w.write_3bd(tbl.direction.to_point3());
                w.write_bl_u32(tbl.col_widths.len() as u32);
                w.write_bl_u32(tbl.row_heights.len() as u32);
                for &cw in &tbl.col_widths { w.write_bd(cw); }
                for &rh in &tbl.row_heights { w.write_bd(rh); }
                hw.write_handle(5, tbl.table_style_handle);
            }
            class_num("ACAD_TABLE")
        }
        EntityKind::MLeader(ml) => {
            write_mleader(ml, &mut w, ss_opt.as_deref_mut(), &mut hw);
            class_num("MULTILEADER")
        }
        EntityKind::Mesh(m) => {
            w.write_bs(m.version);
            w.write_bit(m.blend_crease);
            w.write_bl(m.subdivision_levels);
            w.write_bl_u32(m.vertices.len() as u32);
            for &v in &m.vertices { w.write_3bd(v); }
            let face_list_len: usize = m.faces.iter().map(|f| 1 + f.len()).sum();
            w.write_bl_u32(face_list_len as u32);
            for f in &m.faces {
                w.write_bl_u32(f.len() as u32);
                for &idx in f { w.write_bl_u32(idx); }
            }
            w.write_bl_u32(m.edges.len() as u32);
            for &(a, b, _) in &m.edges {
                w.write_bl_u32(a);
                w.write_bl_u32(b);
            }
            let creases: Vec<f64> = m.edges.iter().filter_map(|&(_, _, c)| c).collect();
            w.write_bl_u32(creases.len() as u32);
            for c in creases {
                w.write_bd(c);
            }
            w.write_bl(0);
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

fn write_common_text_data(
    t: &TextEntity,
    w: &mut BitWriter,
    mut ss: Option<&mut BitWriter>,
    hw: &mut BitWriter,
) {
    if w.version <= CadVersion::R14 {
        w.write_bd(t.insertion_point.z);
        w.write_2rd(t.insertion_point.xy());
        w.write_2rd(t.alignment_point.map_or(Point2::ZERO, |p| p.xy()));
        w.write_3bd(t.extrusion.to_point3());
        w.write_bd(t.thickness);
        w.write_bd(t.oblique_angle);
        w.write_bd(t.rotation);
        w.write_bd(t.height);
        w.write_bd(t.width_factor);
        write_str_to(ss.as_deref_mut(), w, &t.value);
        w.write_bs_u16(t.generation_flags);
        w.write_bs(t.h_align);
        w.write_bs(t.v_align);
        hw.write_handle(5, t.style_handle);
        return;
    }

    let mut df = 0u8;
    if t.insertion_point.z == 0.0 { df |= 0x01; }
    if t.alignment_point.is_none() { df |= 0x02; }
    if t.oblique_angle == 0.0 { df |= 0x04; }
    if t.rotation == 0.0 { df |= 0x08; }
    if (t.width_factor - 1.0).abs() < 1e-12 { df |= 0x10; }
    if t.generation_flags == 0 { df |= 0x20; }
    if t.h_align == 0 { df |= 0x40; }
    if t.v_align == 0 { df |= 0x80; }
    w.write_rc(df);
    if (df & 0x01) == 0 { w.write_rd(t.insertion_point.z); }
    w.write_2rd(t.insertion_point.xy());
    if let Some(ap) = t.alignment_point {
        w.write_2dd(ap.xy(), t.insertion_point.xy());
    }
    w.write_be(t.extrusion);
    w.write_bt(t.thickness);
    if (df & 0x04) == 0 { w.write_rd(t.oblique_angle); }
    if (df & 0x08) == 0 { w.write_rd(t.rotation); }
    w.write_rd(t.height);
    if (df & 0x10) == 0 { w.write_rd(t.width_factor); }
    write_str_to(ss, w, &t.value);
    if (df & 0x20) == 0 { w.write_bs_u16(t.generation_flags); }
    if (df & 0x40) == 0 { w.write_bs(t.h_align); }
    if (df & 0x80) == 0 { w.write_bs(t.v_align); }
    hw.write_handle(5, t.style_handle);
}

fn write_mtext_body(
    m: &MTextEntity,
    w: &mut BitWriter,
    mut ss: Option<&mut BitWriter>,
    hw: &mut BitWriter,
) {
    let ver = w.version;
    w.write_3bd(m.insertion_point);
    w.write_3bd(m.extrusion.to_point3());
    w.write_3bd(m.x_axis_dir.to_point3());
    w.write_bd(m.rect_width);
    if ver >= CadVersion::R2007 { w.write_bd(m.rect_height); }
    w.write_bd(m.text_height);
    w.write_bs(m.attachment_point);
    w.write_bs(m.drawing_direction);
    w.write_bd(0.0);
    w.write_bd(0.0);
    write_str_to(ss.as_deref_mut(), w, &m.value);
    hw.write_handle(5, m.style_handle);
    if ver >= CadVersion::R2000 {
        w.write_bs(m.line_spacing_style);
        w.write_bd(m.line_spacing_factor);
        w.write_bit(false);
    }
    if ver >= CadVersion::R2004 {
        w.write_bl(m.background_fill);
        if (m.background_fill & 1) != 0
            || (ver >= CadVersion::R2018 && (m.background_fill & 0x10) != 0)
        {
            w.write_bd(m.background_scale);
            let bg = m.background_color.as_ref().unwrap_or(&Color::ByLayer);
            w.write_cmc(bg, ss);
            w.write_bl(m.background_transparency);
        }
    }
    if ver >= CadVersion::R2018 {
        w.write_bit(true); // not_annotative
        w.write_bs(0);
        w.write_bit(true);
        hw.write_handle(4, Handle::NULL);
        w.write_bl(i32::from(m.attachment_point));
        w.write_3bd(m.x_axis_dir.to_point3());
        w.write_3bd(m.insertion_point);
        w.write_bd(m.rect_width);
        w.write_bd(m.rect_height);
        w.write_bd(0.0);
        w.write_bd(0.0);
        w.write_bs(m.column_type);
        if m.column_type != 0 {
            w.write_bl(0);
            w.write_bd(m.column_width);
            w.write_bd(m.column_gutter);
            w.write_bit(m.column_auto_height);
            w.write_bit(m.column_flow_reversed);
        }
    }
}

fn write_attr_common(
    a: &AttributeCommon,
    w: &mut BitWriter,
    mut ss: Option<&mut BitWriter>,
    hw: &mut BitWriter,
) {
    let text = TextEntity {
        insertion_point: a.insertion_point,
        alignment_point: a.alignment_point,
        height: a.height,
        value: a.value.clone(),
        rotation: a.rotation,
        oblique_angle: a.oblique_angle,
        width_factor: a.width_factor,
        thickness: a.thickness,
        extrusion: a.extrusion,
        generation_flags: a.generation_flags,
        h_align: a.h_align,
        v_align: a.v_align,
        style_name: a.style_name.clone(),
        style_handle: a.style_handle,
    };
    write_common_text_data(&text, w, ss.as_deref_mut(), hw);
    if w.version >= CadVersion::R2010 { w.write_rc(0); }
    if w.version >= CadVersion::R2018 {
        if let Some(mt) = &a.mtext {
            w.write_rc(2);
            write_entity_common(&EntityCommon::default(), w, ss.as_deref_mut(), hw);
            write_mtext_body(mt, w, ss.as_deref_mut(), hw);
            w.write_bs(0);
        } else {
            w.write_rc(1);
        }
    }
    write_str_to(ss, w, &a.tag);
    w.write_bs(a.field_length);
    w.write_rc(a.flags);
    if w.version >= CadVersion::R2007 {
        w.write_bit(a.lock_position);
    }
}

fn write_dimension(
    d: &DimensionEntity,
    w: &mut BitWriter,
    mut ss: Option<&mut BitWriter>,
    hw: &mut BitWriter,
) -> u16 {
    let ver = w.version;
    let c = &d.common;
    if ver >= CadVersion::R2010 { w.write_rc(c.version); }
    w.write_3bd(c.extrusion.to_point3());
    w.write_2rd(c.text_midpoint.xy());
    w.write_bd(c.text_midpoint.z);
    let flags1 = u8::from((c.dim_type_flags & 128) == 0);
    w.write_rc(flags1);
    write_str_to(ss.as_deref_mut(), w, &c.user_text);
    let _ = ss;
    w.write_bd(c.text_rotation);
    w.write_bd(c.horizontal_direction);
    w.write_3bd(c.insertion_scale.to_point3());
    w.write_bd(0.0);
    if ver >= CadVersion::R2000 {
        w.write_bs(c.attachment_point);
        w.write_bs(c.line_spacing_style);
        w.write_bd(c.line_spacing_factor);
        w.write_bd(c.actual_measurement);
    }
    if ver >= CadVersion::R2007 {
        w.write_bit(false);
        w.write_bit(c.flip_arrow1);
        w.write_bit(c.flip_arrow2);
    }
    w.write_2rd(c.insertion_point.xy());

    let ot = match &d.kind {
        DimensionKind::Ordinate { feature_location, leader_endpoint, is_x_type } => {
            w.write_3bd(c.definition_point);
            w.write_3bd(*feature_location);
            w.write_3bd(*leader_endpoint);
            w.write_rc(u8::from(*is_x_type));
            0x14
        }
        DimensionKind::Rotated { ext_line1_start, ext_line2_start, rotation_angle, oblique_angle } => {
            w.write_3bd(*ext_line1_start);
            w.write_3bd(*ext_line2_start);
            w.write_3bd(c.definition_point);
            w.write_bd(*oblique_angle);
            w.write_bd(*rotation_angle);
            0x15
        }
        DimensionKind::Aligned { ext_line1_start, ext_line2_start, oblique_angle } => {
            w.write_3bd(*ext_line1_start);
            w.write_3bd(*ext_line2_start);
            w.write_3bd(c.definition_point);
            w.write_bd(*oblique_angle);
            0x16
        }
        DimensionKind::Angular3Point { ext_line1_start, ext_line2_start, vertex_point } => {
            w.write_3bd(c.definition_point);
            w.write_3bd(*ext_line1_start);
            w.write_3bd(*ext_line2_start);
            w.write_3bd(*vertex_point);
            0x17
        }
        DimensionKind::Angular2Line { line1_start, line1_end, line2_start, arc_point } => {
            w.write_2rd(arc_point.xy());
            w.write_3bd(*line1_start);
            w.write_3bd(*line1_end);
            w.write_3bd(*line2_start);
            w.write_3bd(c.definition_point);
            0x18
        }
        DimensionKind::Radius { chord_point, leader_length } => {
            w.write_3bd(c.definition_point);
            w.write_3bd(*chord_point);
            w.write_bd(*leader_length);
            0x19
        }
        DimensionKind::Diameter { chord_point, leader_length } => {
            w.write_3bd(*chord_point);
            w.write_3bd(c.definition_point);
            w.write_bd(*leader_length);
            0x1A
        }
        DimensionKind::ArcLength { ext_line1_start, ext_line2_start, arc_point } => {
            w.write_3bd(*ext_line1_start);
            w.write_3bd(*ext_line2_start);
            w.write_3bd(*arc_point);
            w.write_bd(0.0);
            0x16
        }
    };
    hw.write_handle(3, c.style_handle);
    hw.write_handle(2, c.block_handle);
    ot
}

fn write_mleader(
    ml: &MLeaderEntity,
    w: &mut BitWriter,
    mut ss: Option<&mut BitWriter>,
    hw: &mut BitWriter,
) {
    let ver = w.version;
    if ver >= CadVersion::R2010 {
        w.write_bs(ml.class_version);
    }
    w.write_bl_u32(ml.branches.len() as u32);
    for br in &ml.branches {
        w.write_bit(br.has_last_leader_line);
        w.write_bit(br.has_dogleg_vector);
        w.write_3bd(br.last_leader_line_point);
        w.write_3bd(br.dogleg_vector.to_point3());
        w.write_bl(0);
        w.write_bl(br.leader_index);
        w.write_bd(br.dogleg_length);
        w.write_bl_u32(br.lines.len() as u32);
        for ln in &br.lines {
            w.write_bl_u32(ln.vertices.len() as u32);
            for &pt in &ln.vertices {
                w.write_3bd(pt);
            }
            w.write_bl(0);
            w.write_bl(ln.line_index);
            if ver >= CadVersion::R2010 {
                w.write_bs(ml.leader_type);
                w.write_cmc(&ml.line_color, ss.as_deref_mut());
                hw.write_handle(5, ml.linetype_handle);
                w.write_bl(ml.lineweight.to_dxf_i16() as i32);
                w.write_bd(ml.arrow_size);
                hw.write_handle(5, ml.arrow_head_handle);
                w.write_bl(0);
            }
        }
        if ver >= CadVersion::R2010 {
            w.write_bs(0);
        }
    }
    w.write_bd(ml.scale);
    w.write_3bd(ml.base_point);
    w.write_bd(ml.mtext.as_ref().map_or(2.5, |m| m.height));
    w.write_bd(ml.arrow_size);
    w.write_bd(ml.dogleg_length);
    w.write_bs(0);
    w.write_bs(0);
    w.write_bs(0);
    w.write_bs(0);
    if let Some(mt) = &ml.mtext {
        w.write_bit(true);
        write_str_to(ss.as_deref_mut(), w, &mt.text);
        w.write_3bd(ml.normal.to_point3());
        hw.write_handle(5, mt.style_handle);
        w.write_3bd(mt.location);
        w.write_3bd(mt.direction.to_point3());
        w.write_bd(mt.rotation);
        w.write_bd(mt.width);
        w.write_bd(mt.height);
        w.write_bd(mt.line_spacing_factor);
        w.write_bs(mt.line_spacing_style);
        w.write_cmc(&mt.color, ss.as_deref_mut());
        w.write_bs(mt.alignment);
        w.write_bs(mt.flow_direction);
        w.write_cmc(&Color::ByBlock, ss.as_deref_mut());
        w.write_bd(1.5);
        w.write_bl(0);
        w.write_bit(false);
        w.write_bit(false);
        w.write_bs(0);
        w.write_bit(false);
        w.write_bd(0.0);
        w.write_bd(0.0);
        w.write_bit(false);
        w.write_bl(0);
        w.write_bit(true);
        w.write_bit(false);
    } else if let Some(blk) = &ml.block {
        w.write_bit(false);
        w.write_bit(true);
        hw.write_handle(4, blk.block_handle);
        w.write_3bd(blk.normal.to_point3());
        w.write_3bd(blk.location);
        w.write_3bd(blk.scale.to_point3());
        w.write_bd(blk.rotation);
        w.write_cmc(&blk.color, ss.as_deref_mut());
        for i in 0..16 {
            w.write_bd(if i % 5 == 0 { 1.0 } else { 0.0 });
        }
    } else {
        w.write_bit(false);
        w.write_bit(false);
    }
    w.write_3bd(ml.label_position);
    w.write_3bd(ml.x_axis_dir.to_point3());
    w.write_3bd(Point3::new(0.0, 1.0, 0.0));
    w.write_bit(false);
    if ver >= CadVersion::R2010 {
        w.write_bs(0);
        w.write_bs(0);
    }
    hw.write_handle(5, ml.style_handle);
    w.write_bl(0);
    w.write_bs(ml.leader_type);
    w.write_cmc(&ml.line_color, ss.as_deref_mut());
    hw.write_handle(5, ml.linetype_handle);
    w.write_bl(ml.lineweight.to_dxf_i16() as i32);
    w.write_bit(ml.has_landing);
    w.write_bit(ml.has_dogleg);
    w.write_bd(ml.dogleg_length);
    hw.write_handle(5, ml.arrow_head_handle);
    w.write_bd(ml.arrow_size);
    w.write_bs(ml.content_type);
    hw.write_handle(5, ml.mtext.as_ref().map_or(Handle::NULL, |m| m.style_handle));
    w.write_bs(0);
    w.write_bs(0);
    w.write_bs(0);
    w.write_bs(0);
    w.write_cmc(&Color::ByBlock, ss.as_deref_mut());
    w.write_bit(false);
    hw.write_handle(5, ml.block.as_ref().map_or(Handle::NULL, |b| b.block_handle));
    w.write_cmc(&Color::ByBlock, ss.as_deref_mut());
    w.write_3bd(Point3::new(1.0, 1.0, 1.0));
    w.write_bd(0.0);
    w.write_bs(0);
    w.write_bit(false);
    if ver <= CadVersion::R2007 {
        w.write_bl(0);
    }
    w.write_bl(0);
    w.write_bit(false);
    w.write_bs(0);
    w.write_bs(0);
    w.write_bd(ml.scale);
    if ver >= CadVersion::R2010 {
        w.write_bs(0);
        w.write_bs(0);
        w.write_bs(0);
    }
    if ver >= CadVersion::R2013 {
        w.write_bit(false);
    }
    let _ = ss;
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
