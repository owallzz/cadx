//! DXF `BLOCKS` and `ENTITIES` readers and writers (including R12 downconversion and XDATA).

use crate::tokenizer::{DxfEmitter, DxfToken};
use crust_core::entities::*;
use crust_core::error::{Diagnostic, ReadMode, Result};
use crust_core::handle::Handle;
use crust_core::math::{Point2, Point3, Vec3};
use crust_core::style::{Color, LineWeight, PlotStyleMode, Transparency};
use crust_core::tables::BlockRecord;
use crust_core::version::CadVersion;
use crust_core::xdata::{AcisEntityData, AcisFormat, ExtendedData, ProxyGraphics, XDataItem};
use crust_core::Document;

/// Reads tokens inside `SECTION / BLOCKS` up to `0 ENDSEC`.
pub fn read_blocks(
    tokens: &[DxfToken],
    doc: &mut Document,
    mode: ReadMode,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<()> {
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = &tokens[i];
        if tok.code == 0 && tok.value.as_str().is_some_and(|s| s.eq_ignore_ascii_case("BLOCK")) {
            i += 1;
            let blk_hdr_start = i;
            while i < tokens.len() && tokens[i].code != 0 {
                i += 1;
            }
            let hdr_tokens = &tokens[blk_hdr_start..i];
            let block_handle = apply_block_header(hdr_tokens, doc);

            // Read block entities until `0 ENDBLK`
            while i < tokens.len() {
                if tokens[i].code == 0 {
                    let etype = tokens[i].value.as_str().unwrap_or("");
                    if etype.eq_ignore_ascii_case("ENDBLK") {
                        i += 1;
                        let end_start = i;
                        while i < tokens.len() && tokens[i].code != 0 {
                            i += 1;
                        }
                        if let Some(eh) = find_handle(&tokens[end_start..i]) {
                            doc.handles.observe(eh);
                            if let Some(b) = doc.blocks.get_mut(block_handle) {
                                b.endblk_handle = eh;
                            }
                        }
                        break;
                    }
                    if etype.eq_ignore_ascii_case("ENDSEC") {
                        break;
                    }
                    if let Some(entity) = read_one_entity(tokens, &mut i, doc, mode, diagnostics)? {
                        doc.insert_entity_raw(entity, block_handle);
                    }
                } else {
                    i += 1;
                }
            }
        } else {
            i += 1;
        }
    }
    Ok(())
}

fn apply_block_header(tokens: &[DxfToken], doc: &mut Document) -> Handle {
    let mut name = String::new();
    let mut origin = Point3::ZERO;
    let mut flags = 0u16;
    let mut xref_path = String::new();
    let mut desc = String::new();
    let mut owner_h = Handle::NULL;
    let mut begin_h = Handle::NULL;

    for t in tokens {
        match t.code {
            1 => xref_path = t.value.clone().into_string(),
            2 | 3 => {
                let s = t.value.clone().into_string();
                if !s.is_empty() {
                    name = s;
                }
            }
            4 => desc = t.value.clone().into_string(),
            5 => {
                if let Some(h) = t.value.as_str().and_then(Handle::from_hex) {
                    begin_h = h;
                    doc.handles.observe(h);
                }
            }
            330 => {
                if let Some(h) = t.value.as_str().and_then(Handle::from_hex) {
                    owner_h = h;
                    doc.handles.observe(h);
                }
            }
            10 => origin.x = t.value.as_f64().unwrap_or(0.0),
            20 => origin.y = t.value.as_f64().unwrap_or(0.0),
            30 => origin.z = t.value.as_f64().unwrap_or(0.0),
            70 => flags = t.value.as_i32().unwrap_or(0) as u16,
            _ => {}
        }
    }

    if name.is_empty() {
        name = format!("*ANON_{}", doc.blocks.len());
    }

    if let Some(existing) = if !owner_h.is_null() {
        doc.blocks.get_mut(owner_h)
    } else {
        doc.blocks.get_by_name_mut(&name)
    } {
        existing.flags = flags;
        existing.origin = origin;
        existing.xref_path = xref_path;
        existing.description = desc;
        existing.is_anonymous = (flags & 1) != 0;
        existing.has_attributes = (flags & 2) != 0;
        existing.is_xref = (flags & 4) != 0;
        existing.xref_is_overlaid = (flags & 8) != 0;
        if !begin_h.is_null() {
            existing.block_begin_handle = begin_h;
        }
        return existing.handle;
    }

    let bh = if !owner_h.is_null() {
        owner_h
    } else {
        doc.handles.alloc()
    };
    let end_h = doc.handles.alloc();
    doc.blocks.insert(BlockRecord {
        handle: bh,
        owner_handle: doc.blocks.handle,
        name,
        flags,
        origin,
        xref_path,
        description: desc,
        block_begin_handle: if begin_h.is_null() { doc.handles.alloc() } else { begin_h },
        endblk_handle: end_h,
        is_anonymous: (flags & 1) != 0,
        has_attributes: (flags & 2) != 0,
        is_xref: (flags & 4) != 0,
        xref_is_overlaid: (flags & 8) != 0,
        ..Default::default()
    })
}

/// Reads tokens inside `SECTION / ENTITIES` up to `0 ENDSEC`.
pub fn read_entities(
    tokens: &[DxfToken],
    doc: &mut Document,
    mode: ReadMode,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<()> {
    let ms_h = doc.ensure_block("*Model_Space", Point3::ZERO);
    let ps_h = doc.ensure_block("*Paper_Space", Point3::ZERO);

    let mut i = 0usize;
    while i < tokens.len() {
        if tokens[i].code == 0 {
            if let Some(entity) = read_one_entity(tokens, &mut i, doc, mode, diagnostics)? {
                let owner_block = if !entity.common.owner_handle.is_null()
                    && doc.blocks.get(entity.common.owner_handle).is_some()
                {
                    entity.common.owner_handle
                } else if entity.common.in_paperspace {
                    ps_h
                } else {
                    ms_h
                };
                doc.insert_entity_raw(entity, owner_block);
            }
        } else {
            i += 1;
        }
    }
    Ok(())
}

fn find_handle(tokens: &[DxfToken]) -> Option<Handle> {
    tokens
        .iter()
        .find(|t| t.code == 5)
        .and_then(|t| t.value.as_str())
        .and_then(Handle::from_hex)
}

fn read_one_entity(
    tokens: &[DxfToken],
    cursor: &mut usize,
    doc: &mut Document,
    _mode: ReadMode,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Option<Entity>> {
    if *cursor >= tokens.len() || tokens[*cursor].code != 0 {
        return Ok(None);
    }
    let etype = tokens[*cursor]
        .value
        .as_str()
        .unwrap_or("")
        .to_ascii_uppercase();
    *cursor += 1;

    let body_start = *cursor;
    while *cursor < tokens.len() && tokens[*cursor].code != 0 {
        *cursor += 1;
    }
    let rec_tokens = &tokens[body_start..*cursor];
    let (body, xdata) = split_entity_xdata(rec_tokens);
    let mut common = parse_entity_common(body, xdata, doc);

    let kind = match etype.as_str() {
        "POINT" => EntityKind::Point(parse_point(body)),
        "LINE" => EntityKind::Line(parse_line(body)),
        "CIRCLE" => EntityKind::Circle(parse_circle(body)),
        "ARC" => EntityKind::Arc(parse_arc(body)),
        "ELLIPSE" => EntityKind::Ellipse(parse_ellipse(body)),
        "RAY" => EntityKind::Ray(parse_ray(body)),
        "XLINE" => EntityKind::XLine(parse_xline(body)),
        "SOLID" => EntityKind::Solid(parse_solid(body)),
        "TRACE" => EntityKind::Trace(parse_trace(body)),
        "3DFACE" => EntityKind::Face3D(parse_face3d(body)),
        "LWPOLYLINE" => EntityKind::LwPolyline(parse_lwpolyline(body)),
        "SPLINE" => EntityKind::Spline(parse_spline(body)),
        "TEXT" => EntityKind::Text(parse_text(body)),
        "MTEXT" => EntityKind::MText(parse_mtext(body)),
        "ATTDEF" => EntityKind::Attdef(parse_attdef(body)),
        "ATTRIB" => EntityKind::Attrib(parse_attrib(common.clone(), body)),
        "HATCH" => EntityKind::Hatch(parse_hatch(body)),
        "DIMENSION" => EntityKind::Dimension(parse_dimension(body)),
        "LEADER" => EntityKind::Leader(parse_leader(body)),
        "MULTILEADER" | "MLEADER" => EntityKind::MLeader(parse_mleader(body)),
        "TOLERANCE" => EntityKind::Tolerance(parse_tolerance(body)),
        "MLINE" => EntityKind::MLine(parse_mline(body)),
        "VIEWPORT" => EntityKind::Viewport(parse_viewport(body, doc)),
        "3DSOLID" => EntityKind::Solid3D(parse_acis(body, doc)),
        "BODY" => EntityKind::Body(parse_acis(body, doc)),
        "REGION" => EntityKind::Region(parse_acis(body, doc)),
        "IMAGE" => EntityKind::Image(parse_raster(body)),
        "WIPEOUT" => EntityKind::Wipeout(parse_raster(body)),
        "ACAD_TABLE" => EntityKind::Table(parse_table(body, doc)),
        "SHAPE" => EntityKind::Shape(parse_shape(body)),
        "MESH" => EntityKind::Mesh(parse_mesh(body)),
        "OLE2FRAME" => EntityKind::Ole2Frame(parse_ole2frame(body)),
        "PDFUNDERLAY" => EntityKind::Underlay(parse_underlay(UnderlayKind::Pdf, body, doc)),
        "DWFUNDERLAY" => EntityKind::Underlay(parse_underlay(UnderlayKind::Dwf, body, doc)),
        "DGNUNDERLAY" => EntityKind::Underlay(parse_underlay(UnderlayKind::Dgn, body, doc)),
        "POLYLINE" => parse_compound_polyline(body, tokens, cursor, doc)?,
        "INSERT" => {
            let has_attribs = opt_i32(body, 66).unwrap_or(0) != 0;
            let mut ins = parse_insert(body);
            if has_attribs {
                while *cursor < tokens.len() && tokens[*cursor].code == 0 {
                    let sub = tokens[*cursor].value.as_str().unwrap_or("");
                    if sub.eq_ignore_ascii_case("ATTRIB") {
                        *cursor += 1;
                        let s = *cursor;
                        while *cursor < tokens.len() && tokens[*cursor].code != 0 {
                            *cursor += 1;
                        }
                        let (ab, ax) = split_entity_xdata(&tokens[s..*cursor]);
                        let ac = parse_entity_common(ab, ax, doc);
                        ins.attribs.push(parse_attrib(ac, ab));
                    } else if sub.eq_ignore_ascii_case("SEQEND") {
                        *cursor += 1;
                        let s = *cursor;
                        while *cursor < tokens.len() && tokens[*cursor].code != 0 {
                            *cursor += 1;
                        }
                        if let Some(sh) = find_handle(&tokens[s..*cursor]) {
                            doc.handles.observe(sh);
                            ins.seqend_handle = sh;
                        }
                        break;
                    } else {
                        break;
                    }
                }
            }
            EntityKind::Insert(ins)
        }
        "SEQEND" | "VERTEX" => {
            return Ok(None);
        }
        other => {
            diagnostics.push(
                Diagnostic::info("DXF_PROXY_ENTITY", format!("preserved custom entity '{other}'"))
                    .with_location(common.handle.to_hex()),
            );
            let mut proxy = ProxyEntityData {
                dxf_name: other.to_string(),
                orig_data_format_is_dxf: true,
                raw_dxf_pairs: rec_tokens
                    .iter()
                    .map(|t| (t.code, t.value.clone().into_string()))
                    .collect(),
                ..Default::default()
            };
            if let Some(c) = doc.classes.get_by_dxf_name(other) {
                proxy.class_id = c.class_number;
                proxy.cpp_class_name = c.cpp_class_name.clone();
            }
            if let Some(c95) = opt_i32(body, 95) {
                proxy.app_class_id = c95 as u32;
            }
            EntityKind::ProxyEntity(proxy)
        }
    };

    if common.handle.is_null() {
        common.handle = doc.handles.alloc();
    }

    Ok(Some(Entity { common, kind }))
}

fn split_entity_xdata(tokens: &[DxfToken]) -> (&[DxfToken], ExtendedData) {
    if let Some(pos) = tokens.iter().position(|t| t.code == 1001) {
        (&tokens[..pos], parse_xdata(&tokens[pos..]))
    } else {
        (tokens, ExtendedData::default())
    }
}

/// Parses DXF extended entity data groups `1001..=1071`.
pub fn parse_xdata(tokens: &[DxfToken]) -> ExtendedData {
    let mut xdata = ExtendedData::default();
    let mut current_app = "ACAD".to_string();
    let mut i = 0usize;
    while i < tokens.len() {
        let t = &tokens[i];
        match t.code {
            1001 => {
                current_app = t.value.clone().into_string();
                xdata.apps.entry(current_app.clone()).or_default();
            }
            1000 => xdata.push(&current_app, XDataItem::String(t.value.clone().into_string())),
            1002 => {
                let open = t.value.as_str() == Some("{");
                xdata.push(&current_app, XDataItem::ControlBrace { open });
            }
            1003 => xdata.push(&current_app, XDataItem::LayerName(t.value.clone().into_string())),
            1004 => {
                if let Some(b) = t.value.as_bytes() {
                    xdata.push(&current_app, XDataItem::BinaryChunk(b));
                }
            }
            1005 => {
                if let Some(h) = t.value.as_str().and_then(Handle::from_hex) {
                    xdata.push(&current_app, XDataItem::Handle(h));
                }
            }
            1010..=1013 => {
                let code = t.code;
                let x = t.value.as_f64().unwrap_or(0.0);
                let mut y = 0.0;
                let mut z = 0.0;
                if i + 1 < tokens.len() && tokens[i + 1].code == code + 10 {
                    y = tokens[i + 1].value.as_f64().unwrap_or(0.0);
                    i += 1;
                }
                if i + 1 < tokens.len() && tokens[i + 1].code == code + 20 {
                    z = tokens[i + 1].value.as_f64().unwrap_or(0.0);
                    i += 1;
                }
                let pt = Point3::new(x, y, z);
                let item = match code {
                    1010 => XDataItem::Point3D(pt),
                    1011 => XDataItem::WorldSpacePosition(pt),
                    1012 => XDataItem::WorldSpaceDisplacement(pt),
                    _ => XDataItem::WorldDirection(pt),
                };
                xdata.push(&current_app, item);
            }
            1040 => xdata.push(&current_app, XDataItem::Real(t.value.as_f64().unwrap_or(0.0))),
            1041 => xdata.push(&current_app, XDataItem::Distance(t.value.as_f64().unwrap_or(0.0))),
            1042 => xdata.push(&current_app, XDataItem::ScaleFactor(t.value.as_f64().unwrap_or(1.0))),
            1070 => xdata.push(&current_app, XDataItem::Int16(t.value.as_i32().unwrap_or(0) as i16)),
            1071 => xdata.push(&current_app, XDataItem::Int32(t.value.as_i32().unwrap_or(0))),
            _ => {}
        }
        i += 1;
    }
    xdata
}

/// Emits DXF XDATA (`1001..=1071`).
pub fn write_xdata(em: &mut DxfEmitter, xdata: &ExtendedData) {
    for (app, items) in &xdata.apps {
        em.str(1001, app);
        for item in items {
            match item {
                XDataItem::String(s) => em.str(1000, s),
                XDataItem::ControlBrace { open } => em.str(1002, if *open { "{" } else { "}" }),
                XDataItem::LayerName(l) => em.str(1003, l),
                XDataItem::BinaryChunk(b) => em.binary_chunk(1004, b),
                XDataItem::Handle(h) => em.handle(1005, *h),
                XDataItem::Point3D(p) => em.pt3(1010, *p),
                XDataItem::WorldSpacePosition(p) => em.pt3(1011, *p),
                XDataItem::WorldSpaceDisplacement(p) => em.pt3(1012, *p),
                XDataItem::WorldDirection(p) => em.pt3(1013, *p),
                XDataItem::Real(v) => em.f64(1040, *v),
                XDataItem::Distance(v) => em.f64(1041, *v),
                XDataItem::ScaleFactor(v) => em.f64(1042, *v),
                XDataItem::Int16(v) => em.i16(1070, *v),
                XDataItem::Int32(v) => em.i32(1071, *v),
            }
        }
    }
}

fn parse_entity_common(tokens: &[DxfToken], xdata: ExtendedData, doc: &mut Document) -> EntityCommon {
    let mut common = EntityCommon {
        xdata,
        ..Default::default()
    };
    let mut in_reactors = false;
    let mut in_xdic = false;
    let mut true_color: Option<Color> = None;
    let mut color_book: Option<String> = None;
    let mut proxy_bytes: Vec<u8> = Vec::new();
    let mut saw_entity_subclass = false;

    for t in tokens {
        if t.code == 100 && t.value.as_str() == Some("AcDbEntity") {
            saw_entity_subclass = true;
            continue;
        }
        match t.code {
            102 => {
                let s = t.value.as_str().unwrap_or("");
                if s.eq_ignore_ascii_case("{ACAD_REACTORS") {
                    in_reactors = true;
                } else if s.eq_ignore_ascii_case("{ACAD_XDICTIONARY") {
                    in_xdic = true;
                } else if s == "}" {
                    in_reactors = false;
                    in_xdic = false;
                }
            }
            5 if common.handle.is_null() => {
                if let Some(h) = t.value.as_str().and_then(Handle::from_hex) {
                    doc.handles.observe(h);
                    common.handle = h;
                }
            }
            330 => {
                if let Some(h) = t.value.as_str().and_then(Handle::from_hex) {
                    doc.handles.observe(h);
                    if in_reactors {
                        common.reactors.push(h);
                    } else if common.owner_handle.is_null() {
                        common.owner_handle = h;
                    }
                }
            }
            360 if in_xdic => {
                if let Some(h) = t.value.as_str().and_then(Handle::from_hex) {
                    doc.handles.observe(h);
                    common.xdic_handle = h;
                }
            }
            6 => common.linetype = t.value.clone().into_string(),
            8 => common.layer = t.value.clone().into_string(),
            48 => common.linetype_scale = t.value.as_f64().unwrap_or(1.0),
            60 => common.invisible = t.value.as_bool().unwrap_or(false),
            62 => {
                if saw_entity_subclass || !tokens.iter().any(|x| x.code == 100) {
                    common.color = Color::from_dxf_aci(t.value.as_i32().unwrap_or(256) as i16);
                }
            }
            67 => common.in_paperspace = t.value.as_bool().unwrap_or(false),
            284 => common.shadow_mode = t.value.as_i32().unwrap_or(0) as u8,
            370 => common.lineweight = LineWeight::from_dxf_i16(t.value.as_i32().unwrap_or(-1) as i16),
            347 => {
                if let Some(h) = t.value.as_str().and_then(Handle::from_hex) {
                    common.material_handle = h;
                }
            }
            380 => common.plotstyle_mode = PlotStyleMode::from_u8(t.value.as_i32().unwrap_or(0) as u8),
            390 => {
                if let Some(h) = t.value.as_str().and_then(Handle::from_hex) {
                    common.plotstyle_handle = h;
                }
            }
            420 => {
                if let Some(v) = t.value.as_i32() {
                    true_color = Some(Color::from_dxf_truecolor(v));
                }
            }
            430 => color_book = Some(t.value.clone().into_string()),
            440 => {
                if let Some(v) = t.value.as_i32() {
                    common.transparency = Transparency::from_dxf_i32(v);
                }
            }
            310 => {
                if let Some(b) = t.value.as_bytes() {
                    proxy_bytes.extend_from_slice(&b);
                }
            }
            _ => {}
        }
    }

    if let Some(Color::TrueColor { r, g, b }) = true_color {
        if let Some(combined) = color_book {
            let (book_name, color_name) = match combined.split_once('$') {
                Some((bk, nm)) => (bk.to_string(), nm.to_string()),
                None => (String::new(), combined),
            };
            common.color = Color::ColorBook {
                book_name,
                color_name,
                r,
                g,
                b,
            };
        } else {
            common.color = Color::TrueColor { r, g, b };
        }
    }
    if !proxy_bytes.is_empty() {
        common.proxy_graphics = Some(ProxyGraphics {
            raw_bytes: proxy_bytes,
            chunks: Vec::new(),
        });
    }
    common
}

// Helper extractors
fn opt_f64(tokens: &[DxfToken], code: i32) -> Option<f64> {
    tokens
        .iter()
        .find(|t| t.code == code)
        .and_then(|t| t.value.as_f64())
}
fn opt_i32(tokens: &[DxfToken], code: i32) -> Option<i32> {
    tokens
        .iter()
        .find(|t| t.code == code)
        .and_then(|t| t.value.as_i32())
}
fn opt_str(tokens: &[DxfToken], code: i32) -> Option<String> {
    tokens
        .iter()
        .find(|t| t.code == code)
        .map(|t| t.value.clone().into_string())
}
fn opt_handle(tokens: &[DxfToken], code: i32) -> Handle {
    tokens
        .iter()
        .find(|t| t.code == code)
        .and_then(|t| t.value.as_str())
        .and_then(Handle::from_hex)
        .unwrap_or(Handle::NULL)
}
fn pt3(tokens: &[DxfToken], cx: i32, cy: i32, cz: i32) -> Point3 {
    Point3::new(
        opt_f64(tokens, cx).unwrap_or(0.0),
        opt_f64(tokens, cy).unwrap_or(0.0),
        opt_f64(tokens, cz).unwrap_or(0.0),
    )
}
fn vec3_extr(tokens: &[DxfToken]) -> Vec3 {
    Vec3::new(
        opt_f64(tokens, 210).unwrap_or(0.0),
        opt_f64(tokens, 220).unwrap_or(0.0),
        opt_f64(tokens, 230).unwrap_or(1.0),
    )
}

fn parse_point(t: &[DxfToken]) -> PointEntity {
    PointEntity {
        position: pt3(t, 10, 20, 30),
        thickness: opt_f64(t, 39).unwrap_or(0.0),
        extrusion: vec3_extr(t),
        x_axis_angle: opt_f64(t, 50).unwrap_or(0.0).to_radians(),
    }
}

fn parse_line(t: &[DxfToken]) -> LineEntity {
    LineEntity {
        start: pt3(t, 10, 20, 30),
        end: pt3(t, 11, 21, 31),
        thickness: opt_f64(t, 39).unwrap_or(0.0),
        extrusion: vec3_extr(t),
    }
}

fn parse_circle(t: &[DxfToken]) -> CircleEntity {
    CircleEntity {
        center: pt3(t, 10, 20, 30),
        radius: opt_f64(t, 40).unwrap_or(0.0),
        thickness: opt_f64(t, 39).unwrap_or(0.0),
        extrusion: vec3_extr(t),
    }
}

fn parse_arc(t: &[DxfToken]) -> ArcEntity {
    ArcEntity {
        center: pt3(t, 10, 20, 30),
        radius: opt_f64(t, 40).unwrap_or(0.0),
        start_angle: opt_f64(t, 50).unwrap_or(0.0).to_radians(),
        end_angle: opt_f64(t, 51).unwrap_or(180.0).to_radians(),
        thickness: opt_f64(t, 39).unwrap_or(0.0),
        extrusion: vec3_extr(t),
    }
}

fn parse_ellipse(t: &[DxfToken]) -> EllipseEntity {
    EllipseEntity {
        center: pt3(t, 10, 20, 30),
        major_axis: pt3(t, 11, 21, 31).to_vec3(),
        extrusion: vec3_extr(t),
        minor_ratio: opt_f64(t, 40).unwrap_or(1.0),
        // Note: DXF ELLIPSE groups 41 and 42 are radians directly!
        start_param: opt_f64(t, 41).unwrap_or(0.0),
        end_param: opt_f64(t, 42).unwrap_or(std::f64::consts::TAU),
    }
}

fn parse_ray(t: &[DxfToken]) -> RayEntity {
    RayEntity {
        base_point: pt3(t, 10, 20, 30),
        direction: pt3(t, 11, 21, 31).to_vec3(),
    }
}

fn parse_xline(t: &[DxfToken]) -> XLineEntity {
    XLineEntity {
        base_point: pt3(t, 10, 20, 30),
        direction: pt3(t, 11, 21, 31).to_vec3(),
    }
}

fn parse_4_corners_2d(t: &[DxfToken]) -> ([Point2; 4], f64, f64, Vec3) {
    let corners = [
        Point2::new(opt_f64(t, 10).unwrap_or(0.0), opt_f64(t, 20).unwrap_or(0.0)),
        Point2::new(opt_f64(t, 11).unwrap_or(0.0), opt_f64(t, 21).unwrap_or(0.0)),
        Point2::new(opt_f64(t, 12).unwrap_or(0.0), opt_f64(t, 22).unwrap_or(0.0)),
        Point2::new(opt_f64(t, 13).unwrap_or(0.0), opt_f64(t, 23).unwrap_or(0.0)),
    ];
    let elev = opt_f64(t, 30).unwrap_or(0.0);
    let thick = opt_f64(t, 39).unwrap_or(0.0);
    (corners, elev, thick, vec3_extr(t))
}

fn parse_solid(t: &[DxfToken]) -> SolidEntity {
    let (corners, elevation, thickness, extrusion) = parse_4_corners_2d(t);
    SolidEntity {
        corners,
        elevation,
        thickness,
        extrusion,
    }
}

fn parse_trace(t: &[DxfToken]) -> TraceEntity {
    let (corners, elevation, thickness, extrusion) = parse_4_corners_2d(t);
    TraceEntity {
        corners,
        elevation,
        thickness,
        extrusion,
    }
}

fn parse_face3d(t: &[DxfToken]) -> Face3DEntity {
    Face3DEntity {
        corners: [
            pt3(t, 10, 20, 30),
            pt3(t, 11, 21, 31),
            pt3(t, 12, 22, 32),
            pt3(t, 13, 23, 33),
        ],
        invisible_edges: opt_i32(t, 70).unwrap_or(0) as u8,
    }
}

fn parse_lwpolyline(t: &[DxfToken]) -> LwPolylineEntity {
    let mut lp = LwPolylineEntity {
        flags: opt_i32(t, 70).unwrap_or(0) as u16,
        constant_width: opt_f64(t, 43),
        elevation: opt_f64(t, 38).unwrap_or(0.0),
        thickness: opt_f64(t, 39).unwrap_or(0.0),
        extrusion: vec3_extr(t),
        vertices: Vec::new(),
    };
    let mut current: Option<LwVertex> = None;
    for tok in t {
        match tok.code {
            10 => {
                if let Some(v) = current.take() {
                    lp.vertices.push(v);
                }
                current = Some(LwVertex::new(tok.value.as_f64().unwrap_or(0.0), 0.0));
            }
            20 => if let Some(v) = &mut current { v.y = tok.value.as_f64().unwrap_or(0.0); },
            40 => if let Some(v) = &mut current { v.start_width = tok.value.as_f64().unwrap_or(0.0); },
            41 => if let Some(v) = &mut current { v.end_width = tok.value.as_f64().unwrap_or(0.0); },
            42 => if let Some(v) = &mut current { v.bulge = tok.value.as_f64().unwrap_or(0.0); },
            91 => if let Some(v) = &mut current { v.id = tok.value.as_i32().unwrap_or(0); },
            _ => {}
        }
    }
    if let Some(v) = current {
        lp.vertices.push(v);
    }
    lp
}

fn parse_compound_polyline(
    hdr: &[DxfToken],
    tokens: &[DxfToken],
    cursor: &mut usize,
    doc: &mut Document,
) -> Result<EntityKind> {
    let flags = opt_i32(hdr, 70).unwrap_or(0) as u16;
    let elev = opt_f64(hdr, 30).unwrap_or(0.0);
    let thick = opt_f64(hdr, 39).unwrap_or(0.0);
    let extr = vec3_extr(hdr);
    let d_sw = opt_f64(hdr, 40).unwrap_or(0.0);
    let d_ew = opt_f64(hdr, 41).unwrap_or(0.0);
    let m_count = opt_i32(hdr, 71).unwrap_or(0) as u16;
    let n_count = opt_i32(hdr, 72).unwrap_or(0) as u16;
    let m_smooth = opt_i32(hdr, 73).unwrap_or(0) as u16;
    let n_smooth = opt_i32(hdr, 74).unwrap_or(0) as u16;
    let smooth_type = opt_i32(hdr, 75).unwrap_or(0) as u16;

    let mut raw_vertices = Vec::new();
    let mut seqend_h = Handle::NULL;

    while *cursor < tokens.len() && tokens[*cursor].code == 0 {
        let sub = tokens[*cursor].value.as_str().unwrap_or("");
        if sub.eq_ignore_ascii_case("VERTEX") {
            *cursor += 1;
            let vs = *cursor;
            while *cursor < tokens.len() && tokens[*cursor].code != 0 {
                *cursor += 1;
            }
            let vt = &tokens[vs..*cursor];
            let vh = find_handle(vt).unwrap_or_else(|| doc.handles.alloc());
            doc.handles.observe(vh);
            raw_vertices.push((vh, vt));
        } else if sub.eq_ignore_ascii_case("SEQEND") {
            *cursor += 1;
            let ss = *cursor;
            while *cursor < tokens.len() && tokens[*cursor].code != 0 {
                *cursor += 1;
            }
            if let Some(sh) = find_handle(&tokens[ss..*cursor]) {
                doc.handles.observe(sh);
                seqend_h = sh;
            }
            break;
        } else {
            break;
        }
    }

    if (flags & 64) != 0 {
        let mut vertices = Vec::new();
        let mut vertex_handles = Vec::new();
        let mut faces = Vec::new();
        for (vh, vt) in raw_vertices {
            let vflags = opt_i32(vt, 70).unwrap_or(0) as u8;
            if (vflags & 128) != 0 && (vflags & 64) == 0 {
                faces.push(PolyfaceFace {
                    handle: vh,
                    indices: [
                        opt_i32(vt, 71).unwrap_or(0),
                        opt_i32(vt, 72).unwrap_or(0),
                        opt_i32(vt, 73).unwrap_or(0),
                        opt_i32(vt, 74).unwrap_or(0),
                    ],
                    color: opt_i32(vt, 62).map(|c| Color::from_dxf_aci(c as i16)),
                    layer: opt_str(vt, 8),
                });
            } else {
                vertex_handles.push(vh);
                vertices.push(pt3(vt, 10, 20, 30));
            }
        }
        Ok(EntityKind::PolyfaceMesh(PolyfaceMeshEntity {
            flags,
            vertices,
            faces,
            vertex_handles,
            seqend_handle: seqend_h,
        }))
    } else if (flags & 16) != 0 {
        let vertices = raw_vertices.iter().map(|(_, vt)| pt3(vt, 10, 20, 30)).collect();
        let vertex_handles = raw_vertices.iter().map(|(h, _)| *h).collect();
        Ok(EntityKind::PolygonMesh(PolygonMeshEntity {
            flags,
            m_count,
            n_count,
            m_smooth_density: m_smooth,
            n_smooth_density: n_smooth,
            smooth_type,
            vertices,
            vertex_handles,
            seqend_handle: seqend_h,
        }))
    } else if (flags & 8) != 0 {
        let vertices = raw_vertices.iter().map(|(_, vt)| pt3(vt, 10, 20, 30)).collect();
        let vertex_handles = raw_vertices.iter().map(|(h, _)| *h).collect();
        Ok(EntityKind::Polyline3D(Polyline3DEntity {
            flags,
            curve_smooth_type: smooth_type,
            vertices,
            vertex_handles,
            seqend_handle: seqend_h,
        }))
    } else {
        let vertices = raw_vertices
            .into_iter()
            .map(|(vh, vt)| PolylineVertex2D {
                handle: vh,
                position: pt3(vt, 10, 20, 30),
                start_width: opt_f64(vt, 40).unwrap_or(d_sw),
                end_width: opt_f64(vt, 41).unwrap_or(d_ew),
                bulge: opt_f64(vt, 42).unwrap_or(0.0),
                flags: opt_i32(vt, 70).unwrap_or(0) as u8,
                tangent_dir: opt_f64(vt, 50).unwrap_or(0.0).to_radians(),
                id: opt_i32(vt, 91).unwrap_or(0),
            })
            .collect();
        Ok(EntityKind::Polyline2D(Polyline2DEntity {
            flags,
            curve_smooth_type: smooth_type,
            default_start_width: d_sw,
            default_end_width: d_ew,
            elevation: elev,
            thickness: thick,
            extrusion: extr,
            vertices,
            seqend_handle: seqend_h,
        }))
    }
}

fn parse_spline(t: &[DxfToken]) -> SplineEntity {
    let mut sp = SplineEntity {
        flags: opt_i32(t, 70).unwrap_or(8),
        degree: opt_i32(t, 71).unwrap_or(3),
        knot_tolerance: opt_f64(t, 42).unwrap_or(1e-7),
        control_tolerance: opt_f64(t, 43).unwrap_or(1e-7),
        fit_tolerance: opt_f64(t, 44).unwrap_or(1e-7),
        normal: vec3_extr(t),
        ..Default::default()
    };

    if let Some(sx) = opt_f64(t, 12) {
        sp.start_tangent = Some(Vec3::new(
            sx,
            opt_f64(t, 22).unwrap_or(0.0),
            opt_f64(t, 32).unwrap_or(0.0),
        ));
    }
    if let Some(ex) = opt_f64(t, 13) {
        sp.end_tangent = Some(Vec3::new(
            ex,
            opt_f64(t, 23).unwrap_or(0.0),
            opt_f64(t, 33).unwrap_or(0.0),
        ));
    }

    let mut cur_ctrl: Option<Point3> = None;
    let mut cur_fit: Option<Point3> = None;
    for tok in t {
        match tok.code {
            40 => sp.knots.push(tok.value.as_f64().unwrap_or(0.0)),
            41 => sp.weights.push(tok.value.as_f64().unwrap_or(1.0)),
            10 => {
                if let Some(p) = cur_ctrl.take() {
                    sp.control_points.push(p);
                }
                cur_ctrl = Some(Point3::new(tok.value.as_f64().unwrap_or(0.0), 0.0, 0.0));
            }
            20 => if let Some(p) = &mut cur_ctrl { p.y = tok.value.as_f64().unwrap_or(0.0); },
            30 => if let Some(p) = &mut cur_ctrl { p.z = tok.value.as_f64().unwrap_or(0.0); },
            11 => {
                if let Some(p) = cur_fit.take() {
                    sp.fit_points.push(p);
                }
                cur_fit = Some(Point3::new(tok.value.as_f64().unwrap_or(0.0), 0.0, 0.0));
            }
            21 => if let Some(p) = &mut cur_fit { p.y = tok.value.as_f64().unwrap_or(0.0); },
            31 => if let Some(p) = &mut cur_fit { p.z = tok.value.as_f64().unwrap_or(0.0); },
            _ => {}
        }
    }
    if let Some(p) = cur_ctrl {
        sp.control_points.push(p);
    }
    if let Some(p) = cur_fit {
        sp.fit_points.push(p);
    }
    sp
}

fn parse_text(t: &[DxfToken]) -> TextEntity {
    let align_pt = opt_f64(t, 11).map(|x| {
        Point3::new(
            x,
            opt_f64(t, 21).unwrap_or(0.0),
            opt_f64(t, 31).unwrap_or(0.0),
        )
    });
    TextEntity {
        insertion_point: pt3(t, 10, 20, 30),
        alignment_point: align_pt,
        height: opt_f64(t, 40).unwrap_or(2.5),
        value: opt_str(t, 1).unwrap_or_default(),
        rotation: opt_f64(t, 50).unwrap_or(0.0).to_radians(),
        oblique_angle: opt_f64(t, 51).unwrap_or(0.0).to_radians(),
        width_factor: opt_f64(t, 41).unwrap_or(1.0),
        thickness: opt_f64(t, 39).unwrap_or(0.0),
        extrusion: vec3_extr(t),
        generation_flags: opt_i32(t, 71).unwrap_or(0) as u16,
        h_align: opt_i32(t, 72).unwrap_or(0) as i16,
        v_align: opt_i32(t, 73).unwrap_or(0) as i16,
        style_name: opt_str(t, 7).unwrap_or_else(|| "STANDARD".to_string()),
        style_handle: Handle::NULL,
    }
}

fn parse_mtext(t: &[DxfToken]) -> MTextEntity {
    let mut text = String::new();
    for tok in t {
        if tok.code == 3 {
            text.push_str(&tok.value.clone().into_string());
        }
    }
    for tok in t {
        if tok.code == 1 {
            text.push_str(&tok.value.clone().into_string());
        }
    }
    let x_dir = if let Some(x) = opt_f64(t, 11) {
        Vec3::new(
            x,
            opt_f64(t, 21).unwrap_or(0.0),
            opt_f64(t, 31).unwrap_or(0.0),
        )
        .normalized_or_z()
    } else if let Some(rot_deg) = opt_f64(t, 50) {
        let r = rot_deg.to_radians();
        Vec3::new(r.cos(), r.sin(), 0.0)
    } else {
        Vec3::X_AXIS
    };

    MTextEntity {
        insertion_point: pt3(t, 10, 20, 30),
        extrusion: vec3_extr(t),
        x_axis_dir: x_dir,
        text_height: opt_f64(t, 40).unwrap_or(2.5),
        rect_width: opt_f64(t, 41).unwrap_or(0.0),
        rect_height: opt_f64(t, 46).unwrap_or(0.0),
        attachment_point: opt_i32(t, 71).unwrap_or(1) as i16,
        drawing_direction: opt_i32(t, 72).unwrap_or(1) as i16,
        line_spacing_style: opt_i32(t, 73).unwrap_or(1) as i16,
        line_spacing_factor: opt_f64(t, 44).unwrap_or(1.0),
        value: text,
        style_name: opt_str(t, 7).unwrap_or_else(|| "STANDARD".to_string()),
        background_fill: opt_i32(t, 90).unwrap_or(0),
        background_color: opt_i32(t, 421)
            .map(Color::from_dxf_truecolor)
            .or_else(|| opt_i32(t, 63).map(|c| Color::from_dxf_aci(c as i16))),
        background_scale: opt_f64(t, 45).unwrap_or(1.5),
        background_transparency: opt_i32(t, 441).unwrap_or(0),
        column_type: opt_i32(t, 75).unwrap_or(0) as i16,
        column_count: opt_i32(t, 76).unwrap_or(0) as i16,
        column_flow_reversed: opt_i32(t, 78).unwrap_or(0) != 0,
        column_auto_height: opt_i32(t, 79).unwrap_or(1) != 0,
        column_width: opt_f64(t, 48).unwrap_or(0.0),
        column_gutter: opt_f64(t, 49).unwrap_or(0.0),
        ..Default::default()
    }
}

fn parse_attr_common(t: &[DxfToken]) -> AttributeCommon {
    let align_pt = opt_f64(t, 11).map(|x| {
        Point3::new(
            x,
            opt_f64(t, 21).unwrap_or(0.0),
            opt_f64(t, 31).unwrap_or(0.0),
        )
    });
    AttributeCommon {
        handle: find_handle(t).unwrap_or(Handle::NULL),
        insertion_point: pt3(t, 10, 20, 30),
        alignment_point: align_pt,
        height: opt_f64(t, 40).unwrap_or(2.5),
        value: opt_str(t, 1).unwrap_or_default(),
        tag: opt_str(t, 2).unwrap_or_default(),
        flags: opt_i32(t, 70).unwrap_or(0) as u8,
        field_length: opt_i32(t, 73).unwrap_or(0) as i16,
        rotation: opt_f64(t, 50).unwrap_or(0.0).to_radians(),
        oblique_angle: opt_f64(t, 51).unwrap_or(0.0).to_radians(),
        width_factor: opt_f64(t, 41).unwrap_or(1.0),
        thickness: opt_f64(t, 39).unwrap_or(0.0),
        extrusion: vec3_extr(t),
        generation_flags: opt_i32(t, 71).unwrap_or(0) as u16,
        h_align: opt_i32(t, 72).unwrap_or(0) as i16,
        v_align: opt_i32(t, 74).unwrap_or(0) as i16,
        style_name: opt_str(t, 7).unwrap_or_else(|| "STANDARD".to_string()),
        style_handle: Handle::NULL,
        lock_position: opt_i32(t, 280).unwrap_or(0) != 0,
        mtext: None,
    }
}

fn parse_attrib(common: EntityCommon, t: &[DxfToken]) -> AttribEntity {
    AttribEntity {
        common,
        attr: parse_attr_common(t),
    }
}

fn parse_attdef(t: &[DxfToken]) -> AttdefEntity {
    AttdefEntity {
        attr: parse_attr_common(t),
        prompt: opt_str(t, 3).unwrap_or_default(),
        version: opt_i32(t, 280).unwrap_or(0) as u8,
    }
}

fn parse_insert(t: &[DxfToken]) -> InsertEntity {
    InsertEntity {
        block_name: opt_str(t, 2).unwrap_or_default(),
        block_handle: Handle::NULL,
        position: pt3(t, 10, 20, 30),
        scale: Vec3::new(
            opt_f64(t, 41).unwrap_or(1.0),
            opt_f64(t, 42).unwrap_or(1.0),
            opt_f64(t, 43).unwrap_or(1.0),
        ),
        rotation: opt_f64(t, 50).unwrap_or(0.0).to_radians(),
        extrusion: vec3_extr(t),
        columns: opt_i32(t, 70).unwrap_or(1).max(1) as u16,
        rows: opt_i32(t, 71).unwrap_or(1).max(1) as u16,
        column_spacing: opt_f64(t, 44).unwrap_or(0.0),
        row_spacing: opt_f64(t, 45).unwrap_or(0.0),
        attribs: Vec::new(),
        seqend_handle: Handle::NULL,
    }
}

fn parse_hatch(t: &[DxfToken]) -> HatchEntity {
    let mut h = HatchEntity {
        elevation: opt_f64(t, 30).unwrap_or(0.0),
        extrusion: vec3_extr(t),
        pattern_name: opt_str(t, 2).unwrap_or_else(|| "SOLID".to_string()),
        is_solid: opt_i32(t, 70).unwrap_or(1) != 0,
        associative: opt_i32(t, 71).unwrap_or(0) != 0,
        hatch_style: opt_i32(t, 75).unwrap_or(0) as i16,
        pattern_type: opt_i32(t, 76).unwrap_or(1) as i16,
        pattern_angle: opt_f64(t, 52).unwrap_or(0.0).to_radians(),
        pattern_scale: opt_f64(t, 41).unwrap_or(1.0),
        double_hatch: opt_i32(t, 77).unwrap_or(0) != 0,
        pixel_size: opt_f64(t, 47).unwrap_or(0.0),
        ..Default::default()
    };

    // Structured sequential walk starting at `91` (num boundary loops)
    let Some(start91) = t.iter().position(|tok| tok.code == 91) else {
        return h;
    };
    let num_loops = t[start91].value.as_i32().unwrap_or(0).max(0) as usize;
    let mut i = start91 + 1;

    for _ in 0..num_loops {
        if i >= t.len() {
            break;
        }
        let mut lp = HatchBoundaryLoop::default();
        if t[i].code == 92 {
            lp.flags = t[i].value.as_i32().unwrap_or(1);
            i += 1;
        }
        let is_poly = (lp.flags & 2) != 0;
        if is_poly {
            let mut has_bulge = false;
            if i < t.len() && t[i].code == 72 {
                has_bulge = t[i].value.as_bool().unwrap_or(false);
                i += 1;
            }
            if i < t.len() && t[i].code == 73 {
                lp.polyline_closed = t[i].value.as_bool().unwrap_or(true);
                i += 1;
            }
            let vcount = if i < t.len() && t[i].code == 93 {
                let c = t[i].value.as_i32().unwrap_or(0).max(0) as usize;
                i += 1;
                c
            } else {
                0
            };
            for _ in 0..vcount {
                if i >= t.len() {
                    break;
                }
                let x = if t[i].code == 10 {
                    let v = t[i].value.as_f64().unwrap_or(0.0);
                    i += 1;
                    v
                } else {
                    0.0
                };
                let y = if i < t.len() && t[i].code == 20 {
                    let v = t[i].value.as_f64().unwrap_or(0.0);
                    i += 1;
                    v
                } else {
                    0.0
                };
                let bulge = if has_bulge && i < t.len() && t[i].code == 42 {
                    let v = t[i].value.as_f64().unwrap_or(0.0);
                    i += 1;
                    v
                } else {
                    0.0
                };
                lp.polyline_vertices.push(HatchPolyVertex { x, y, bulge });
            }
        } else {
            let ecount = if i < t.len() && t[i].code == 93 {
                let c = t[i].value.as_i32().unwrap_or(0).max(0) as usize;
                i += 1;
                c
            } else {
                0
            };
            for _ in 0..ecount {
                if i >= t.len() {
                    break;
                }
                let etype = if t[i].code == 72 {
                    let v = t[i].value.as_i32().unwrap_or(1);
                    i += 1;
                    v
                } else {
                    1
                };
                let mut edge_end = i;
                while edge_end < t.len() && !matches!(t[edge_end].code, 72 | 97 | 92 | 75) {
                    edge_end += 1;
                }
                let eslice = &t[i..edge_end];
                i = edge_end;
                match etype {
                    1 => lp.edges.push(HatchEdge::Line {
                        start: Point2::new(
                            opt_f64(eslice, 10).unwrap_or(0.0),
                            opt_f64(eslice, 20).unwrap_or(0.0),
                        ),
                        end: Point2::new(
                            opt_f64(eslice, 11).unwrap_or(0.0),
                            opt_f64(eslice, 21).unwrap_or(0.0),
                        ),
                    }),
                    2 => lp.edges.push(HatchEdge::Arc {
                        center: Point2::new(
                            opt_f64(eslice, 10).unwrap_or(0.0),
                            opt_f64(eslice, 20).unwrap_or(0.0),
                        ),
                        radius: opt_f64(eslice, 40).unwrap_or(0.0),
                        start_angle: opt_f64(eslice, 50).unwrap_or(0.0).to_radians(),
                        end_angle: opt_f64(eslice, 51).unwrap_or(360.0).to_radians(),
                        ccw: opt_i32(eslice, 73).unwrap_or(1) != 0,
                    }),
                    3 => lp.edges.push(HatchEdge::Ellipse {
                        center: Point2::new(
                            opt_f64(eslice, 10).unwrap_or(0.0),
                            opt_f64(eslice, 20).unwrap_or(0.0),
                        ),
                        major_axis: Point2::new(
                            opt_f64(eslice, 11).unwrap_or(1.0),
                            opt_f64(eslice, 21).unwrap_or(0.0),
                        ),
                        minor_ratio: opt_f64(eslice, 40).unwrap_or(1.0),
                        start_angle: opt_f64(eslice, 50).unwrap_or(0.0).to_radians(),
                        end_angle: opt_f64(eslice, 51).unwrap_or(360.0).to_radians(),
                        ccw: opt_i32(eslice, 73).unwrap_or(1) != 0,
                    }),
                    4 => {
                        let mut knots = Vec::new();
                        let mut weights = Vec::new();
                        let mut ctrl = Vec::new();
                        let mut fit = Vec::new();
                        let mut cx: Option<f64> = None;
                        let mut fx: Option<f64> = None;
                        for et in eslice {
                            match et.code {
                                40 => knots.push(et.value.as_f64().unwrap_or(0.0)),
                                42 => weights.push(et.value.as_f64().unwrap_or(1.0)),
                                10 => cx = et.value.as_f64(),
                                20 => if let Some(x) = cx.take() {
                                    ctrl.push(Point2::new(x, et.value.as_f64().unwrap_or(0.0)));
                                },
                                11 => fx = et.value.as_f64(),
                                21 => if let Some(x) = fx.take() {
                                    fit.push(Point2::new(x, et.value.as_f64().unwrap_or(0.0)));
                                },
                                _ => {}
                            }
                        }
                        lp.edges.push(HatchEdge::Spline {
                            degree: opt_i32(eslice, 94).unwrap_or(3),
                            rational: opt_i32(eslice, 73).unwrap_or(0) != 0,
                            periodic: opt_i32(eslice, 74).unwrap_or(0) != 0,
                            knots,
                            control_points: ctrl,
                            weights,
                            fit_points: fit,
                            start_tangent: opt_f64(eslice, 12)
                                .map(|x| Point2::new(x, opt_f64(eslice, 22).unwrap_or(0.0))),
                            end_tangent: opt_f64(eslice, 13)
                                .map(|x| Point2::new(x, opt_f64(eslice, 23).unwrap_or(0.0))),
                        });
                    }
                    _ => {}
                }
            }
        }
        if i < t.len() && t[i].code == 97 {
            let scount = t[i].value.as_i32().unwrap_or(0).max(0) as usize;
            i += 1;
            for _ in 0..scount {
                if i < t.len() && t[i].code == 330 {
                    if let Some(sh) = t[i].value.as_str().and_then(Handle::from_hex) {
                        lp.source_handles.push(sh);
                    }
                    i += 1;
                }
            }
        }
        h.loops.push(lp);
    }

    // Parse remaining post-boundary sections (pattern lines after `78`, seeds after `98`, gradient `450`)
    if let Some(pos78) = t[i..].iter().position(|tok| tok.code == 78) {
        let mut pi = i + pos78;
        let line_count = t[pi].value.as_i32().unwrap_or(0).max(0) as usize;
        pi += 1;
        for _ in 0..line_count {
            if pi >= t.len() {
                break;
            }
            let mut pl = HatchPatternLine::default();
            if t[pi].code == 53 { pl.angle = t[pi].value.as_f64().unwrap_or(0.0).to_radians(); pi += 1; }
            if pi < t.len() && t[pi].code == 43 { pl.base_point.x = t[pi].value.as_f64().unwrap_or(0.0); pi += 1; }
            if pi < t.len() && t[pi].code == 44 { pl.base_point.y = t[pi].value.as_f64().unwrap_or(0.0); pi += 1; }
            if pi < t.len() && t[pi].code == 45 { pl.offset.x = t[pi].value.as_f64().unwrap_or(0.0); pi += 1; }
            if pi < t.len() && t[pi].code == 46 { pl.offset.y = t[pi].value.as_f64().unwrap_or(0.0); pi += 1; }
            if pi < t.len() && t[pi].code == 79 {
                let dcount = t[pi].value.as_i32().unwrap_or(0).max(0) as usize;
                pi += 1;
                for _ in 0..dcount {
                    if pi < t.len() && t[pi].code == 49 {
                        pl.dashes.push(t[pi].value.as_f64().unwrap_or(0.0));
                        pi += 1;
                    }
                }
            }
            h.pattern_lines.push(pl);
        }
        i = pi;
    }

    if let Some(pos98) = t[i..].iter().position(|tok| tok.code == 98) {
        let mut si = i + pos98 + 1;
        let scount = t[i + pos98].value.as_i32().unwrap_or(0).max(0) as usize;
        for _ in 0..scount {
            if si + 1 < t.len() && t[si].code == 10 && t[si + 1].code == 20 {
                h.seed_points.push(Point2::new(
                    t[si].value.as_f64().unwrap_or(0.0),
                    t[si + 1].value.as_f64().unwrap_or(0.0),
                ));
                si += 2;
            }
        }
    }

    if opt_i32(t, 450).unwrap_or(0) != 0 {
        let mut grad = HatchGradient {
            is_gradient: true,
            reserved: opt_i32(t, 451).unwrap_or(0) as u32,
            angle: opt_f64(t, 460).unwrap_or(0.0),
            shift: opt_f64(t, 461).unwrap_or(0.0),
            is_single_color: opt_i32(t, 452).unwrap_or(0) != 0,
            tint: opt_f64(t, 462).unwrap_or(1.0),
            colors: Vec::new(),
            name: opt_str(t, 470).unwrap_or_else(|| "LINEAR".to_string()),
        };
        for (idx, tok) in t.iter().enumerate() {
            if tok.code == 463 {
                let pos = tok.value.as_f64().unwrap_or(0.0);
                let col = if idx + 1 < t.len() && t[idx + 1].code == 421 {
                    Color::from_dxf_truecolor(t[idx + 1].value.as_i32().unwrap_or(0))
                } else {
                    Color::WHITE
                };
                grad.colors.push((pos, col));
            }
        }
        h.gradient = Some(grad);
    }
    h
}

fn parse_dimension(t: &[DxfToken]) -> DimensionEntity {
    let flags = opt_i32(t, 70).unwrap_or(0) as u8;
    let common = DimensionCommon {
        version: opt_i32(t, 280).unwrap_or(0) as u8,
        block_name: opt_str(t, 2).unwrap_or_default(),
        block_handle: Handle::NULL,
        definition_point: pt3(t, 10, 20, 30),
        text_midpoint: pt3(t, 11, 21, 31),
        insertion_point: pt3(t, 12, 22, 32),
        dim_type_flags: flags,
        attachment_point: opt_i32(t, 71).unwrap_or(5) as i16,
        line_spacing_style: opt_i32(t, 72).unwrap_or(1) as i16,
        line_spacing_factor: opt_f64(t, 41).unwrap_or(1.0),
        actual_measurement: opt_f64(t, 42).unwrap_or(0.0),
        user_text: opt_str(t, 1).unwrap_or_default(),
        text_rotation: opt_f64(t, 53).unwrap_or(0.0).to_radians(),
        horizontal_direction: opt_f64(t, 51).unwrap_or(0.0).to_radians(),
        extrusion: vec3_extr(t),
        style_name: opt_str(t, 3).unwrap_or_else(|| "STANDARD".to_string()),
        ..Default::default()
    };

    let p13 = pt3(t, 13, 23, 33);
    let p14 = pt3(t, 14, 24, 34);
    let p15 = pt3(t, 15, 25, 35);
    let p16 = pt3(t, 16, 26, 36);
    let kind = match flags & 0x07 {
        1 => DimensionKind::Aligned {
            ext_line1_start: p13,
            ext_line2_start: p14,
            oblique_angle: opt_f64(t, 52).unwrap_or(0.0).to_radians(),
        },
        2 => DimensionKind::Angular2Line {
            line1_start: p13,
            line1_end: p14,
            line2_start: p15,
            arc_point: p16,
        },
        3 => DimensionKind::Diameter {
            chord_point: p15,
            leader_length: opt_f64(t, 40).unwrap_or(0.0),
        },
        4 => DimensionKind::Radius {
            chord_point: p15,
            leader_length: opt_f64(t, 40).unwrap_or(0.0),
        },
        5 => DimensionKind::Angular3Point {
            ext_line1_start: p13,
            ext_line2_start: p14,
            vertex_point: p15,
        },
        6 => DimensionKind::Ordinate {
            feature_location: p13,
            leader_endpoint: p14,
            is_x_type: (flags & 64) != 0,
        },
        _ => DimensionKind::Rotated {
            ext_line1_start: p13,
            ext_line2_start: p14,
            rotation_angle: opt_f64(t, 50).unwrap_or(0.0).to_radians(),
            oblique_angle: opt_f64(t, 52).unwrap_or(0.0).to_radians(),
        },
    };
    DimensionEntity { common, kind }
}

fn parse_leader(t: &[DxfToken]) -> LeaderEntity {
    let mut vertices = Vec::new();
    let mut cur: Option<Point3> = None;
    for tok in t {
        match tok.code {
            10 => {
                if let Some(p) = cur.take() {
                    vertices.push(p);
                }
                cur = Some(Point3::new(tok.value.as_f64().unwrap_or(0.0), 0.0, 0.0));
            }
            20 => if let Some(p) = &mut cur { p.y = tok.value.as_f64().unwrap_or(0.0); },
            30 => if let Some(p) = &mut cur { p.z = tok.value.as_f64().unwrap_or(0.0); },
            _ => {}
        }
    }
    if let Some(p) = cur {
        vertices.push(p);
    }
    LeaderEntity {
        style_name: opt_str(t, 3).unwrap_or_else(|| "STANDARD".to_string()),
        has_arrowhead: opt_i32(t, 71).unwrap_or(1) != 0,
        path_type: opt_i32(t, 72).unwrap_or(0) as i16,
        annotation_type: opt_i32(t, 73).unwrap_or(3) as i16,
        hookline_direction: opt_i32(t, 74).unwrap_or(0) as i16,
        has_hookline: opt_i32(t, 75).unwrap_or(0) != 0,
        text_height: opt_f64(t, 40).unwrap_or(2.5),
        text_width: opt_f64(t, 41).unwrap_or(0.0),
        vertices,
        annotation_handle: opt_handle(t, 340),
        extrusion: vec3_extr(t),
        x_axis_dir: pt3(t, 11, 21, 31).to_vec3(),
        ..Default::default()
    }
}

fn parse_mleader(t: &[DxfToken]) -> MLeaderEntity {
    let mut ml = MLeaderEntity {
        class_version: opt_i32(t, 270).unwrap_or(2) as i16,
        style_handle: opt_handle(t, 340),
        content_type: opt_i32(t, 172).unwrap_or(2) as i16,
        leader_type: opt_i32(t, 170).unwrap_or(1) as i16,
        scale: opt_f64(t, 45).unwrap_or(1.0),
        arrow_size: opt_f64(t, 42).unwrap_or(2.5),
        label_position: pt3(t, 10, 20, 30),
        base_point: pt3(t, 12, 22, 32),
        normal: pt3(t, 13, 23, 33).to_vec3(),
        ..Default::default()
    };
    if let Some(txt) = opt_str(t, 304) {
        ml.mtext = Some(MLeaderText {
            text: txt,
            location: pt3(t, 12, 22, 32),
            height: opt_f64(t, 41).unwrap_or(2.5),
            ..Default::default()
        });
    }
    let mut verts = Vec::new();
    let mut cur: Option<Point3> = None;
    let mut in_line = false;
    for tok in t {
        if tok.code == 304 && tok.value.as_str() == Some("LEADER_LINE{") {
            in_line = true;
            verts.clear();
        } else if tok.code == 305 && tok.value.as_str() == Some("}") && in_line {
            if let Some(p) = cur.take() {
                verts.push(p);
            }
            if !verts.is_empty() {
                ml.branches.push(MLeaderBranch {
                    lines: vec![MLeaderLine {
                        vertices: std::mem::take(&mut verts),
                        line_index: 0,
                    }],
                    ..Default::default()
                });
            }
            in_line = false;
        } else if in_line {
            match tok.code {
                10 => {
                    if let Some(p) = cur.take() {
                        verts.push(p);
                    }
                    cur = Some(Point3::new(tok.value.as_f64().unwrap_or(0.0), 0.0, 0.0));
                }
                20 => if let Some(p) = &mut cur { p.y = tok.value.as_f64().unwrap_or(0.0); },
                30 => if let Some(p) = &mut cur { p.z = tok.value.as_f64().unwrap_or(0.0); },
                _ => {}
            }
        }
    }
    ml
}

fn parse_tolerance(t: &[DxfToken]) -> ToleranceEntity {
    ToleranceEntity {
        style_name: opt_str(t, 3).unwrap_or_else(|| "STANDARD".to_string()),
        style_handle: Handle::NULL,
        insertion_point: pt3(t, 10, 20, 30),
        x_axis_dir: pt3(t, 11, 21, 31).to_vec3(),
        extrusion: vec3_extr(t),
        text: opt_str(t, 1).unwrap_or_default(),
    }
}

fn parse_mline(t: &[DxfToken]) -> MLineEntity {
    let mut vertices = Vec::new();
    let mut cur: Option<MLineVertex> = None;
    for tok in t {
        match tok.code {
            11 => {
                if let Some(v) = cur.take() {
                    vertices.push(v);
                }
                cur = Some(MLineVertex {
                    position: Point3::new(tok.value.as_f64().unwrap_or(0.0), 0.0, 0.0),
                    ..Default::default()
                });
            }
            21 => if let Some(v) = &mut cur { v.position.y = tok.value.as_f64().unwrap_or(0.0); },
            31 => if let Some(v) = &mut cur { v.position.z = tok.value.as_f64().unwrap_or(0.0); },
            12 => if let Some(v) = &mut cur { v.direction.x = tok.value.as_f64().unwrap_or(0.0); },
            22 => if let Some(v) = &mut cur { v.direction.y = tok.value.as_f64().unwrap_or(0.0); },
            32 => if let Some(v) = &mut cur { v.direction.z = tok.value.as_f64().unwrap_or(0.0); },
            13 => if let Some(v) = &mut cur { v.miter_direction.x = tok.value.as_f64().unwrap_or(0.0); },
            23 => if let Some(v) = &mut cur { v.miter_direction.y = tok.value.as_f64().unwrap_or(0.0); },
            33 => if let Some(v) = &mut cur { v.miter_direction.z = tok.value.as_f64().unwrap_or(0.0); },
            _ => {}
        }
    }
    if let Some(v) = cur {
        vertices.push(v);
    }
    MLineEntity {
        style_name: opt_str(t, 2).unwrap_or_else(|| "STANDARD".to_string()),
        style_handle: opt_handle(t, 340),
        scale: opt_f64(t, 40).unwrap_or(1.0),
        justification: opt_i32(t, 70).unwrap_or(0) as u8,
        flags: opt_i32(t, 71).unwrap_or(0) as u16,
        start_point: pt3(t, 10, 20, 30),
        extrusion: vec3_extr(t),
        num_lines_in_style: opt_i32(t, 73).unwrap_or(2) as u8,
        vertices,
    }
}

fn parse_viewport(t: &[DxfToken], doc: &mut Document) -> ViewportEntity {
    let mut frozen = Vec::new();
    for tok in t {
        if tok.code == 331 {
            if let Some(h) = tok.value.as_str().and_then(Handle::from_hex) {
                doc.handles.observe(h);
                frozen.push(h);
            }
        }
    }
    ViewportEntity {
        center: pt3(t, 10, 20, 30),
        width: opt_f64(t, 40).unwrap_or(10.0),
        height: opt_f64(t, 41).unwrap_or(8.0),
        status: opt_i32(t, 68).unwrap_or(1) as i16,
        id: opt_i32(t, 69).unwrap_or(2) as i16,
        view_center: Point2::new(opt_f64(t, 12).unwrap_or(0.0), opt_f64(t, 22).unwrap_or(0.0)),
        snap_base: Point2::new(opt_f64(t, 13).unwrap_or(0.0), opt_f64(t, 23).unwrap_or(0.0)),
        snap_spacing: Point2::new(opt_f64(t, 14).unwrap_or(0.5), opt_f64(t, 24).unwrap_or(0.5)),
        grid_spacing: Point2::new(opt_f64(t, 15).unwrap_or(0.5), opt_f64(t, 25).unwrap_or(0.5)),
        view_dir: pt3(t, 16, 26, 36).to_vec3(),
        view_target: pt3(t, 17, 27, 37),
        lens_length: opt_f64(t, 42).unwrap_or(50.0),
        front_clip: opt_f64(t, 43).unwrap_or(0.0),
        back_clip: opt_f64(t, 44).unwrap_or(0.0),
        view_height: opt_f64(t, 45).unwrap_or(10.0),
        snap_angle: opt_f64(t, 50).unwrap_or(0.0).to_radians(),
        twist_angle: opt_f64(t, 51).unwrap_or(0.0).to_radians(),
        circle_zoom: opt_i32(t, 72).unwrap_or(1000) as i16,
        flags: opt_i32(t, 90).unwrap_or(0) as u32,
        plotstyle_sheet: opt_str(t, 1).unwrap_or_default(),
        render_mode: opt_i32(t, 281).unwrap_or(0) as u8,
        ucs_per_viewport: opt_i32(t, 74).unwrap_or(0) != 0,
        ucs_origin: pt3(t, 110, 120, 130),
        ucs_xdir: pt3(t, 111, 121, 131).to_vec3(),
        ucs_ydir: pt3(t, 112, 122, 132).to_vec3(),
        ucs_ortho_type: opt_i32(t, 79).unwrap_or(0) as i16,
        ucs_elevation: opt_f64(t, 146).unwrap_or(0.0),
        clip_boundary_handle: opt_handle(t, 340),
        frozen_layers: frozen,
        ..Default::default()
    }
}

/// Self-inverse AutoCAD SAT line encryption/decryption (`0x21..=0x7E` mapped to `0x9F - b`).
pub fn sat_crypt_line(line: &str) -> String {
    line.bytes()
        .map(|b| {
            if (0x21..=0x7E).contains(&b) {
                (0x9F - b) as char
            } else {
                b as char
            }
        })
        .collect()
}

fn parse_acis(t: &[DxfToken], doc: &mut Document) -> AcisEntityData {
    let mut sat_lines = Vec::new();
    let mut chunk_buf = String::new();
    for tok in t {
        match tok.code {
            1 => {
                chunk_buf.push_str(&tok.value.clone().into_string());
                sat_lines.push(sat_crypt_line(&chunk_buf));
                chunk_buf.clear();
            }
            3 => chunk_buf.push_str(&tok.value.clone().into_string()),
            _ => {}
        }
    }
    let history_h = opt_handle(t, 350);
    doc.handles.observe(history_h);
    AcisEntityData {
        empty: sat_lines.is_empty(),
        version: opt_i32(t, 70).unwrap_or(1) as i16,
        format: if !sat_lines.is_empty() {
            Some(AcisFormat::Sat)
        } else {
            None
        },
        sat_lines,
        history_handle: if history_h.is_null() {
            None
        } else {
            Some(history_h)
        },
        ..Default::default()
    }
}

fn parse_raster(t: &[DxfToken]) -> RasterImageEntity {
    let mut clip = Vec::new();
    let mut cx: Option<f64> = None;
    for tok in t {
        match tok.code {
            14 => cx = tok.value.as_f64(),
            24 => if let Some(x) = cx.take() {
                clip.push(Point2::new(x, tok.value.as_f64().unwrap_or(0.0)));
            },
            _ => {}
        }
    }
    RasterImageEntity {
        class_version: opt_i32(t, 90).unwrap_or(0),
        insertion_point: pt3(t, 10, 20, 30),
        u_vector: pt3(t, 11, 21, 31).to_vec3(),
        v_vector: pt3(t, 12, 22, 32).to_vec3(),
        image_size: Point2::new(opt_f64(t, 13).unwrap_or(1.0), opt_f64(t, 23).unwrap_or(1.0)),
        image_def_handle: opt_handle(t, 340),
        display_flags: opt_i32(t, 70).unwrap_or(7) as u16,
        clipping_enabled: opt_i32(t, 280).unwrap_or(0) != 0,
        brightness: opt_i32(t, 281).unwrap_or(50) as i8,
        contrast: opt_i32(t, 282).unwrap_or(50) as i8,
        fade: opt_i32(t, 283).unwrap_or(0) as i8,
        reactor_handle: opt_handle(t, 360),
        clip_boundary_type: opt_i32(t, 71).unwrap_or(1) as i16,
        clip_vertices: clip,
    }
}

fn parse_table(t: &[DxfToken], doc: &mut Document) -> TableEntity {
    let mut tbl = TableEntity {
        insertion_point: pt3(t, 10, 20, 30),
        direction: pt3(t, 11, 21, 31).to_vec3(),
        normal: vec3_extr(t),
        table_style_handle: opt_handle(t, 342),
        block_handle: opt_handle(t, 2),
        flow_direction: opt_i32(t, 70).unwrap_or(0) as i16,
        num_rows: opt_i32(t, 91).unwrap_or(0).max(0) as usize,
        num_cols: opt_i32(t, 92).unwrap_or(0).max(0) as usize,
        ..Default::default()
    };
    doc.handles.observe(tbl.table_style_handle);
    doc.handles.observe(tbl.block_handle);
    let mut row = 0usize;
    let mut col = 0usize;
    for tok in t {
        match tok.code {
            141 => tbl.row_heights.push(tok.value.as_f64().unwrap_or(1.0)),
            142 => tbl.col_widths.push(tok.value.as_f64().unwrap_or(1.0)),
            171 => {
                tbl.cells.push(TableCell {
                    row,
                    col,
                    cell_type: tok.value.as_i32().unwrap_or(1) as i16,
                    ..Default::default()
                });
                col += 1;
                if tbl.num_cols > 0 && col >= tbl.num_cols {
                    col = 0;
                    row += 1;
                }
            }
            1 => if let Some(c) = tbl.cells.last_mut() {
                c.text = tok.value.clone().into_string();
            },
            _ => {}
        }
    }
    tbl
}

fn parse_shape(t: &[DxfToken]) -> ShapeEntity {
    ShapeEntity {
        position: pt3(t, 10, 20, 30),
        size: opt_f64(t, 40).unwrap_or(1.0),
        name: opt_str(t, 2).unwrap_or_default(),
        style_handle: Handle::NULL,
        rotation: opt_f64(t, 50).unwrap_or(0.0).to_radians(),
        width_factor: opt_f64(t, 41).unwrap_or(1.0),
        oblique_angle: opt_f64(t, 51).unwrap_or(0.0).to_radians(),
        thickness: opt_f64(t, 39).unwrap_or(0.0),
        extrusion: vec3_extr(t),
    }
}

fn parse_mesh(t: &[DxfToken]) -> SubDMeshEntity {
    let mut mesh = SubDMeshEntity {
        version: opt_i32(t, 71).unwrap_or(2) as i16,
        blend_crease: opt_i32(t, 72).unwrap_or(0) != 0,
        subdivision_levels: opt_i32(t, 91).unwrap_or(0),
        ..Default::default()
    };
    let mut cur_v: Option<Point3> = None;
    let mut in_faces = false;
    let mut face_rem = 0usize;
    let mut cur_face = Vec::new();
    let mut past_hdr = false;
    for tok in t {
        if tok.code == 92 && !past_hdr {
            past_hdr = true;
            continue;
        }
        if tok.code == 93 {
            if let Some(p) = cur_v.take() {
                mesh.vertices.push(p);
            }
            in_faces = true;
            continue;
        }
        if tok.code == 94 || tok.code == 95 {
            in_faces = false;
            continue;
        }
        if in_faces && tok.code == 90 {
            let v = tok.value.as_i32().unwrap_or(0).max(0) as u32;
            if face_rem == 0 {
                face_rem = v as usize;
                cur_face.clear();
            } else {
                cur_face.push(v);
                face_rem -= 1;
                if face_rem == 0 {
                    mesh.faces.push(std::mem::take(&mut cur_face));
                }
            }
        } else if !in_faces {
            match tok.code {
                10 => {
                    if let Some(p) = cur_v.take() {
                        mesh.vertices.push(p);
                    }
                    cur_v = Some(Point3::new(tok.value.as_f64().unwrap_or(0.0), 0.0, 0.0));
                }
                20 => if let Some(p) = &mut cur_v { p.y = tok.value.as_f64().unwrap_or(0.0); },
                30 => if let Some(p) = &mut cur_v { p.z = tok.value.as_f64().unwrap_or(0.0); },
                _ => {}
            }
        }
    }
    mesh
}

fn parse_ole2frame(t: &[DxfToken]) -> Ole2FrameEntity {
    let mut bytes = Vec::new();
    for tok in t {
        if tok.code == 310 {
            if let Some(b) = tok.value.as_bytes() {
                bytes.extend_from_slice(&b);
            }
        }
    }
    Ole2FrameEntity {
        version: opt_i32(t, 70).unwrap_or(2) as u16,
        app_name: opt_str(t, 3).unwrap_or_default(),
        upper_left: pt3(t, 10, 20, 30),
        lower_right: pt3(t, 11, 21, 31),
        type_flag: opt_i32(t, 71).unwrap_or(0),
        mode: opt_i32(t, 72).unwrap_or(0) as u16,
        lock_aspect: opt_i32(t, 73).unwrap_or(0) as u8,
        binary_data: bytes,
    }
}

fn parse_underlay(kind: UnderlayKind, t: &[DxfToken], doc: &mut Document) -> UnderlayEntity {
    let def_h = opt_handle(t, 340);
    doc.handles.observe(def_h);
    let mut clip = Vec::new();
    let mut cx: Option<f64> = None;
    for tok in t {
        match tok.code {
            11 => cx = tok.value.as_f64(),
            21 => if let Some(x) = cx.take() {
                clip.push(Point2::new(x, tok.value.as_f64().unwrap_or(0.0)));
            },
            _ => {}
        }
    }
    UnderlayEntity {
        kind,
        definition_handle: def_h,
        insertion_point: pt3(t, 10, 20, 30),
        scale: Vec3::new(
            opt_f64(t, 41).unwrap_or(1.0),
            opt_f64(t, 42).unwrap_or(1.0),
            opt_f64(t, 43).unwrap_or(1.0),
        ),
        rotation: opt_f64(t, 50).unwrap_or(0.0).to_radians(),
        extrusion: vec3_extr(t),
        flags: opt_i32(t, 280).unwrap_or(2) as u8,
        contrast: opt_i32(t, 281).unwrap_or(100) as u8,
        fade: opt_i32(t, 282).unwrap_or(0) as u8,
        clip_boundary: clip,
    }
}

/// Emits `SECTION / BLOCKS`.
pub fn write_blocks(em: &mut DxfEmitter, doc: &Document) {
    let ver = doc.version();
    let r13 = ver.requires_dxf_r13_structure();

    em.str(0, "SECTION");
    em.str(2, "BLOCKS");

    for blk in doc.blocks.iter() {
        em.str(0, "BLOCK");
        if r13 {
            em.handle(5, blk.block_begin_handle);
            if ver >= CadVersion::R2000 {
                em.handle(330, blk.handle);
            }
            em.str(100, "AcDbEntity");
            if blk.is_paper_space() {
                em.i16(67, 1);
            }
            em.str(8, "0");
            em.str(100, "AcDbBlockBegin");
        } else {
            em.str(8, "0");
        }
        em.str(2, &blk.name);
        em.i16(70, blk.flags as i16);
        em.pt3(10, blk.origin);
        em.str(3, &blk.name);
        em.str(1, &blk.xref_path);
        if !blk.description.is_empty() {
            em.str(4, &blk.description);
        }

        // Write block entities for non-Model/Paper blocks (Model & Paper entities belong in ENTITIES!)
        if !blk.is_model_space() && !blk.is_paper_space() {
            for &eh in &blk.entity_handles {
                if let Some(ent) = doc.entity(eh) {
                    write_entity(em, ent, doc, ver);
                }
            }
        }

        em.str(0, "ENDBLK");
        if r13 {
            em.handle(5, blk.endblk_handle);
            if ver >= CadVersion::R2000 {
                em.handle(330, blk.handle);
            }
            em.str(100, "AcDbEntity");
            if blk.is_paper_space() {
                em.i16(67, 1);
            }
            em.str(8, "0");
            em.str(100, "AcDbBlockEnd");
        } else {
            em.str(8, "0");
        }
    }

    em.str(0, "ENDSEC");
}

/// Emits `SECTION / ENTITIES` containing all Model Space and Paper Space entities.
pub fn write_entities(em: &mut DxfEmitter, doc: &Document) {
    let ver = doc.version();
    em.str(0, "SECTION");
    em.str(2, "ENTITIES");

    for blk in doc.blocks.iter() {
        if blk.is_model_space() || blk.is_paper_space() {
            for &eh in &blk.entity_handles {
                if let Some(ent) = doc.entity(eh) {
                    write_entity(em, ent, doc, ver);
                }
            }
        }
    }

    em.str(0, "ENDSEC");
}

fn write_entity_common(em: &mut DxfEmitter, common: &EntityCommon, type_name: &str, ver: CadVersion) {
    let r13 = ver.requires_dxf_r13_structure();
    em.str(0, type_name);
    if r13 {
        em.handle(5, common.handle);
        if !common.reactors.is_empty() {
            em.str(102, "{ACAD_REACTORS");
            for &rh in &common.reactors {
                em.handle(330, rh);
            }
            em.str(102, "}");
        }
        if !common.xdic_handle.is_null() {
            em.str(102, "{ACAD_XDICTIONARY");
            em.handle(360, common.xdic_handle);
            em.str(102, "}");
        }
        if ver >= CadVersion::R2000 && !common.owner_handle.is_null() {
            em.handle(330, common.owner_handle);
        }
        em.str(100, "AcDbEntity");
    }
    if common.in_paperspace {
        em.i16(67, 1);
    }
    em.str(8, if common.layer.is_empty() { "0" } else { &common.layer });
    if !common.linetype.eq_ignore_ascii_case("BYLAYER") {
        em.str(6, &common.linetype);
    }
    if common.color != Color::ByLayer {
        em.i16(62, common.color.to_dxf_aci());
        if ver.is_r2004_or_later() {
            if let Some(tc) = common.color.to_dxf_truecolor() {
                em.i32(420, tc);
            }
            if let Color::ColorBook {
                book_name,
                color_name,
                ..
            } = &common.color
            {
                let combined = if book_name.is_empty() {
                    color_name.clone()
                } else {
                    format!("{book_name}${color_name}")
                };
                em.str(430, &combined);
            }
        }
    }
    if ver.is_r2004_or_later() {
        if let Some(tr) = common.transparency.to_dxf_i32() {
            em.i32(440, tr);
        }
    }
    if (common.linetype_scale - 1.0).abs() > 1e-12 {
        em.f64(48, common.linetype_scale);
    }
    if common.invisible {
        em.i16(60, 1);
    }
    if ver >= CadVersion::R2000 && common.lineweight != LineWeight::ByLayer {
        em.i16(370, common.lineweight.to_dxf_i16());
    }
}

fn write_extrusion(em: &mut DxfEmitter, extr: Vec3) {
    if !extr.is_default_z() {
        em.pt3(210, extr.to_point3());
    }
}

/// Writes a single entity to the DXF emitter, downconverting `LWPOLYLINE` on `R12`.
pub fn write_entity(em: &mut DxfEmitter, entity: &Entity, _doc: &Document, ver: CadVersion) {
    let r13 = ver.requires_dxf_r13_structure();
    let common = &entity.common;

    // R12 downconversion for LWPOLYLINE -> classic POLYLINE + VERTEX + SEQEND
    if !r13 {
        if let EntityKind::LwPolyline(lp) = &entity.kind {
            let p2 = Polyline2DEntity {
                flags: lp.flags & 1,
                curve_smooth_type: 0,
                default_start_width: lp.constant_width.unwrap_or(0.0),
                default_end_width: lp.constant_width.unwrap_or(0.0),
                elevation: lp.elevation,
                thickness: lp.thickness,
                extrusion: lp.extrusion,
                vertices: lp
                    .vertices
                    .iter()
                    .map(|v| PolylineVertex2D {
                        position: Point3::new(v.x, v.y, lp.elevation),
                        start_width: v.start_width,
                        end_width: v.end_width,
                        bulge: v.bulge,
                        ..Default::default()
                    })
                    .collect(),
                seqend_handle: Handle::NULL,
            };
            let converted = Entity {
                common: common.clone(),
                kind: EntityKind::Polyline2D(p2),
            };
            write_entity(em, &converted, _doc, ver);
            return;
        }
    }

    // Handle Custom / Proxy Entity directly to preserve exact name
    if let EntityKind::ProxyEntity(p) = &entity.kind {
        let name = if p.dxf_name.is_empty() {
            "ACAD_PROXY_ENTITY"
        } else {
            &p.dxf_name
        };
        write_entity_common(em, common, name, ver);
        for (code, val) in &p.raw_dxf_pairs {
            if !matches!(*code, 0 | 5 | 8 | 67 | 330 | 100 | 1001..=1071) {
                em.str(*code, val);
            }
        }
        write_xdata(em, &common.xdata);
        return;
    }

    write_entity_common(em, common, entity.type_name(), ver);

    match &entity.kind {
        EntityKind::Point(p) => {
            if r13 { em.str(100, "AcDbPoint"); }
            em.pt3(10, p.position);
            if p.thickness != 0.0 { em.f64(39, p.thickness); }
            write_extrusion(em, p.extrusion);
            if p.x_axis_angle != 0.0 { em.f64(50, p.x_axis_angle.to_degrees()); }
        }
        EntityKind::Line(l) => {
            if r13 { em.str(100, "AcDbLine"); }
            if l.thickness != 0.0 { em.f64(39, l.thickness); }
            em.pt3(10, l.start);
            em.pt3(11, l.end);
            write_extrusion(em, l.extrusion);
        }
        EntityKind::Circle(c) => {
            if r13 { em.str(100, "AcDbCircle"); }
            if c.thickness != 0.0 { em.f64(39, c.thickness); }
            em.pt3(10, c.center);
            em.f64(40, c.radius);
            write_extrusion(em, c.extrusion);
        }
        EntityKind::Arc(a) => {
            if r13 { em.str(100, "AcDbCircle"); }
            if a.thickness != 0.0 { em.f64(39, a.thickness); }
            em.pt3(10, a.center);
            em.f64(40, a.radius);
            write_extrusion(em, a.extrusion);
            if r13 { em.str(100, "AcDbArc"); }
            em.f64(50, a.start_angle.to_degrees());
            em.f64(51, a.end_angle.to_degrees());
        }
        EntityKind::Ellipse(e) => {
            if r13 { em.str(100, "AcDbEllipse"); }
            em.pt3(10, e.center);
            em.pt3(11, e.major_axis.to_point3());
            write_extrusion(em, e.extrusion);
            em.f64(40, e.minor_ratio);
            em.f64(41, e.start_param);
            em.f64(42, e.end_param);
        }
        EntityKind::Ray(r) => {
            if r13 { em.str(100, "AcDbRay"); }
            em.pt3(10, r.base_point);
            em.pt3(11, r.direction.to_point3());
        }
        EntityKind::XLine(x) => {
            if r13 { em.str(100, "AcDbXline"); }
            em.pt3(10, x.base_point);
            em.pt3(11, x.direction.to_point3());
        }
        EntityKind::Solid(s) => {
            if r13 { em.str(100, "AcDbTrace"); }
            for (idx, c) in s.corners.iter().enumerate() {
                em.pt2(10 + idx as i32, *c);
                em.f64(30 + idx as i32, s.elevation);
            }
            if s.thickness != 0.0 { em.f64(39, s.thickness); }
            write_extrusion(em, s.extrusion);
        }
        EntityKind::Trace(t) => {
            if r13 { em.str(100, "AcDbTrace"); }
            for (idx, c) in t.corners.iter().enumerate() {
                em.pt2(10 + idx as i32, *c);
                em.f64(30 + idx as i32, t.elevation);
            }
            if t.thickness != 0.0 { em.f64(39, t.thickness); }
            write_extrusion(em, t.extrusion);
        }
        EntityKind::Face3D(f) => {
            if r13 { em.str(100, "AcDbFace"); }
            for (idx, c) in f.corners.iter().enumerate() {
                em.pt3(10 + idx as i32, *c);
            }
            if f.invisible_edges != 0 {
                em.i16(70, i16::from(f.invisible_edges));
            }
        }
        EntityKind::LwPolyline(lp) => {
            em.str(100, "AcDbPolyline");
            em.i32(90, lp.vertices.len() as i32);
            em.i16(70, lp.flags as i16);
            if let Some(cw) = lp.constant_width {
                em.f64(43, cw);
            }
            if lp.elevation != 0.0 { em.f64(38, lp.elevation); }
            if lp.thickness != 0.0 { em.f64(39, lp.thickness); }
            for v in &lp.vertices {
                em.f64(10, v.x);
                em.f64(20, v.y);
                if v.id != 0 { em.i32(91, v.id); }
                if v.start_width != 0.0 { em.f64(40, v.start_width); }
                if v.end_width != 0.0 { em.f64(41, v.end_width); }
                if v.bulge != 0.0 { em.f64(42, v.bulge); }
            }
            write_extrusion(em, lp.extrusion);
        }
        EntityKind::Polyline2D(p2) => {
            if r13 { em.str(100, "AcDb2dPolyline"); }
            em.i16(66, 1);
            em.pt3(10, Point3::new(0.0, 0.0, p2.elevation));
            if p2.thickness != 0.0 { em.f64(39, p2.thickness); }
            em.i16(70, (p2.flags & !24) as i16);
            em.f64(40, p2.default_start_width);
            em.f64(41, p2.default_end_width);
            em.i16(75, p2.curve_smooth_type as i16);
            write_extrusion(em, p2.extrusion);
            write_xdata(em, &common.xdata);
            for v in &p2.vertices {
                em.str(0, "VERTEX");
                if r13 {
                    em.handle(5, v.handle);
                    if ver >= CadVersion::R2000 { em.handle(330, common.handle); }
                    em.str(100, "AcDbEntity");
                }
                em.str(8, &common.layer);
                if r13 {
                    em.str(100, "AcDbVertex");
                    em.str(100, "AcDb2dVertex");
                }
                em.pt3(10, v.position);
                if v.start_width != 0.0 { em.f64(40, v.start_width); }
                if v.end_width != 0.0 { em.f64(41, v.end_width); }
                if v.bulge != 0.0 { em.f64(42, v.bulge); }
                if v.flags != 0 { em.i16(70, i16::from(v.flags)); }
            }
            emit_seqend(em, common, p2.seqend_handle, ver);
            return;
        }
        EntityKind::Polyline3D(p3) => {
            if r13 { em.str(100, "AcDb3dPolyline"); }
            em.i16(66, 1);
            em.pt3(10, Point3::ZERO);
            em.i16(70, (p3.flags | 8) as i16);
            em.i16(75, p3.curve_smooth_type as i16);
            write_xdata(em, &common.xdata);
            for (idx, &v) in p3.vertices.iter().enumerate() {
                let vh = p3.vertex_handles.get(idx).copied().unwrap_or(Handle::NULL);
                em.str(0, "VERTEX");
                if r13 {
                    em.handle(5, vh);
                    if ver >= CadVersion::R2000 { em.handle(330, common.handle); }
                    em.str(100, "AcDbEntity");
                }
                em.str(8, &common.layer);
                if r13 {
                    em.str(100, "AcDbVertex");
                    em.str(100, "AcDb3dPolylineVertex");
                }
                em.pt3(10, v);
                em.i16(70, 32);
            }
            emit_seqend(em, common, p3.seqend_handle, ver);
            return;
        }
        EntityKind::PolygonMesh(pm) => {
            if r13 { em.str(100, "AcDbPolygonMesh"); }
            em.i16(66, 1);
            em.pt3(10, Point3::ZERO);
            em.i16(70, (pm.flags | 16) as i16);
            em.i16(71, pm.m_count as i16);
            em.i16(72, pm.n_count as i16);
            em.i16(73, pm.m_smooth_density as i16);
            em.i16(74, pm.n_smooth_density as i16);
            em.i16(75, pm.smooth_type as i16);
            write_xdata(em, &common.xdata);
            for (idx, &v) in pm.vertices.iter().enumerate() {
                let vh = pm.vertex_handles.get(idx).copied().unwrap_or(Handle::NULL);
                em.str(0, "VERTEX");
                if r13 {
                    em.handle(5, vh);
                    if ver >= CadVersion::R2000 { em.handle(330, common.handle); }
                    em.str(100, "AcDbEntity");
                }
                em.str(8, &common.layer);
                if r13 {
                    em.str(100, "AcDbVertex");
                    em.str(100, "AcDbPolygonMeshVertex");
                }
                em.pt3(10, v);
                em.i16(70, 64);
            }
            emit_seqend(em, common, pm.seqend_handle, ver);
            return;
        }
        EntityKind::PolyfaceMesh(pf) => {
            if r13 { em.str(100, "AcDbPolyFaceMesh"); }
            em.i16(66, 1);
            em.pt3(10, Point3::ZERO);
            em.i16(70, (pf.flags | 64) as i16);
            em.i16(71, pf.vertices.len() as i16);
            em.i16(72, pf.faces.len() as i16);
            write_xdata(em, &common.xdata);
            for (idx, &v) in pf.vertices.iter().enumerate() {
                let vh = pf.vertex_handles.get(idx).copied().unwrap_or(Handle::NULL);
                em.str(0, "VERTEX");
                if r13 {
                    em.handle(5, vh);
                    if ver >= CadVersion::R2000 { em.handle(330, common.handle); }
                    em.str(100, "AcDbEntity");
                }
                em.str(8, &common.layer);
                if r13 {
                    em.str(100, "AcDbVertex");
                    em.str(100, "AcDbPolyFaceMeshVertex");
                }
                em.pt3(10, v);
                em.i16(70, 192);
            }
            for face in &pf.faces {
                em.str(0, "VERTEX");
                if r13 {
                    em.handle(5, face.handle);
                    if ver >= CadVersion::R2000 { em.handle(330, common.handle); }
                    em.str(100, "AcDbEntity");
                }
                em.str(8, face.layer.as_deref().unwrap_or(&common.layer));
                if r13 {
                    em.str(100, "AcDbFaceRecord");
                }
                em.pt3(10, Point3::ZERO);
                em.i16(70, 128);
                for (j, &vi) in face.indices.iter().enumerate() {
                    if vi != 0 {
                        em.i16(71 + j as i32, vi as i16);
                    }
                }
            }
            emit_seqend(em, common, pf.seqend_handle, ver);
            return;
        }
        EntityKind::Spline(s) => {
            if r13 { em.str(100, "AcDbSpline"); }
            em.pt3(210, s.normal.to_point3());
            em.i16(70, s.flags as i16);
            em.i16(71, s.degree as i16);
            em.i16(72, s.knots.len() as i16);
            em.i16(73, s.control_points.len() as i16);
            em.i16(74, s.fit_points.len() as i16);
            em.f64(42, s.knot_tolerance);
            em.f64(43, s.control_tolerance);
            em.f64(44, s.fit_tolerance);
            if let Some(st) = s.start_tangent { em.pt3(12, st.to_point3()); }
            if let Some(et) = s.end_tangent { em.pt3(13, et.to_point3()); }
            for &k in &s.knots { em.f64(40, k); }
            for &w in &s.weights { em.f64(41, w); }
            for &cp in &s.control_points { em.pt3(10, cp); }
            for &fp in &s.fit_points { em.pt3(11, fp); }
        }
        EntityKind::Text(t) => {
            if r13 { em.str(100, "AcDbText"); }
            if t.thickness != 0.0 { em.f64(39, t.thickness); }
            em.pt3(10, t.insertion_point);
            em.f64(40, t.height);
            em.str(1, &t.value);
            if t.rotation != 0.0 { em.f64(50, t.rotation.to_degrees()); }
            if (t.width_factor - 1.0).abs() > 1e-12 { em.f64(41, t.width_factor); }
            if t.oblique_angle != 0.0 { em.f64(51, t.oblique_angle.to_degrees()); }
            if !t.style_name.is_empty() { em.str(7, &t.style_name); }
            if t.generation_flags != 0 { em.i16(71, t.generation_flags as i16); }
            if t.h_align != 0 { em.i16(72, t.h_align); }
            if let Some(ap) = t.alignment_point { em.pt3(11, ap); }
            write_extrusion(em, t.extrusion);
            if r13 { em.str(100, "AcDbText"); }
            if t.v_align != 0 { em.i16(73, t.v_align); }
        }
        EntityKind::MText(m) => {
            if r13 { em.str(100, "AcDbMText"); }
            em.pt3(10, m.insertion_point);
            em.f64(40, m.text_height);
            em.f64(41, m.rect_width);
            em.i16(71, m.attachment_point);
            em.i16(72, m.drawing_direction);
            write_chunked_mtext(em, &m.value);
            em.str(7, &m.style_name);
            write_extrusion(em, m.extrusion);
            em.pt3(11, m.x_axis_dir.to_point3());
            em.i16(73, m.line_spacing_style);
            em.f64(44, m.line_spacing_factor);
            if m.background_fill != 0 {
                em.i32(90, m.background_fill);
                if let Some(bgc) = &m.background_color {
                    em.i16(63, bgc.to_dxf_aci());
                    if let Some(tc) = bgc.to_dxf_truecolor() { em.i32(421, tc); }
                }
                em.f64(45, m.background_scale);
                if m.background_transparency != 0 { em.i32(441, m.background_transparency); }
            }
        }
        EntityKind::Attdef(a) => {
            if r13 { em.str(100, "AcDbText"); }
            em.pt3(10, a.attr.insertion_point);
            em.f64(40, a.attr.height);
            em.str(1, &a.attr.value);
            if a.attr.rotation != 0.0 { em.f64(50, a.attr.rotation.to_degrees()); }
            if r13 { em.str(100, "AcDbAttributeDefinition"); }
            em.str(3, &a.prompt);
            em.str(2, &a.attr.tag);
            em.i16(70, i16::from(a.attr.flags));
        }
        EntityKind::Attrib(a) => {
            if r13 { em.str(100, "AcDbText"); }
            em.pt3(10, a.attr.insertion_point);
            em.f64(40, a.attr.height);
            em.str(1, &a.attr.value);
            if r13 { em.str(100, "AcDbAttribute"); }
            em.str(2, &a.attr.tag);
            em.i16(70, i16::from(a.attr.flags));
        }
        EntityKind::Insert(ins) => {
            if r13 { em.str(100, "AcDbBlockReference"); }
            if !ins.attribs.is_empty() { em.i16(66, 1); }
            em.str(2, &ins.block_name);
            em.pt3(10, ins.position);
            if (ins.scale.x - 1.0).abs() > 1e-12 { em.f64(41, ins.scale.x); }
            if (ins.scale.y - 1.0).abs() > 1e-12 { em.f64(42, ins.scale.y); }
            if (ins.scale.z - 1.0).abs() > 1e-12 { em.f64(43, ins.scale.z); }
            if ins.rotation != 0.0 { em.f64(50, ins.rotation.to_degrees()); }
            if ins.columns > 1 { em.i16(70, ins.columns as i16); em.f64(44, ins.column_spacing); }
            if ins.rows > 1 { em.i16(71, ins.rows as i16); em.f64(45, ins.row_spacing); }
            write_extrusion(em, ins.extrusion);
            write_xdata(em, &common.xdata);
            if !ins.attribs.is_empty() {
                for a in &ins.attribs {
                    let e = Entity {
                        common: EntityCommon {
                            handle: if a.common.handle.is_null() { a.attr.handle } else { a.common.handle },
                            owner_handle: common.handle,
                            layer: common.layer.clone(),
                            ..Default::default()
                        },
                        kind: EntityKind::Attrib(a.clone()),
                    };
                    write_entity(em, &e, _doc, ver);
                }
                emit_seqend(em, common, ins.seqend_handle, ver);
            }
            return;
        }
        EntityKind::Hatch(h) => write_hatch(em, h, ver),
        EntityKind::Dimension(d) => write_dimension(em, d, r13),
        EntityKind::Leader(l) => {
            if r13 { em.str(100, "AcDbLeader"); }
            em.str(3, &l.style_name);
            em.i16(71, i16::from(l.has_arrowhead));
            em.i16(72, l.path_type);
            em.i16(73, l.annotation_type);
            em.i16(74, l.hookline_direction);
            em.i16(75, i16::from(l.has_hookline));
            em.f64(40, l.text_height);
            em.f64(41, l.text_width);
            em.i16(76, l.vertices.len() as i16);
            for &v in &l.vertices { em.pt3(10, v); }
            if !l.annotation_handle.is_null() { em.handle(340, l.annotation_handle); }
            write_extrusion(em, l.extrusion);
            em.pt3(211, l.x_axis_dir.to_point3());
        }
        EntityKind::MLeader(ml) => {
            if r13 { em.str(100, "AcDbMLeader"); }
            em.i16(270, ml.class_version);
            if !ml.style_handle.is_null() { em.handle(340, ml.style_handle); }
            em.i16(170, ml.leader_type);
            em.i16(172, ml.content_type);
            em.f64(42, ml.arrow_size);
            em.f64(45, ml.scale);
            em.pt3(10, ml.label_position);
            em.pt3(12, ml.base_point);
            em.pt3(13, ml.normal.to_point3());
            if let Some(txt) = &ml.mtext {
                em.str(304, &txt.text);
                em.f64(41, txt.height);
            }
            for br in &ml.branches {
                for line in &br.lines {
                    em.str(304, "LEADER_LINE{");
                    for &pt in &line.vertices { em.pt3(10, pt); }
                    em.str(305, "}");
                }
            }
        }
        EntityKind::Tolerance(t) => {
            if r13 { em.str(100, "AcDbFcf"); }
            em.str(3, &t.style_name);
            em.pt3(10, t.insertion_point);
            em.str(1, &t.text);
            write_extrusion(em, t.extrusion);
            em.pt3(11, t.x_axis_dir.to_point3());
        }
        EntityKind::MLine(m) => {
            if r13 { em.str(100, "AcDbMline"); }
            em.str(2, &m.style_name);
            if !m.style_handle.is_null() { em.handle(340, m.style_handle); }
            em.f64(40, m.scale);
            em.i16(70, i16::from(m.justification));
            em.i16(71, m.flags as i16);
            em.i16(72, m.vertices.len() as i16);
            em.i16(73, i16::from(m.num_lines_in_style));
            em.pt3(10, m.start_point);
            write_extrusion(em, m.extrusion);
            for v in &m.vertices {
                em.pt3(11, v.position);
                em.pt3(12, v.direction.to_point3());
                em.pt3(13, v.miter_direction.to_point3());
            }
        }
        EntityKind::Viewport(vp) => {
            if r13 { em.str(100, "AcDbViewport"); }
            em.pt3(10, vp.center);
            em.f64(40, vp.width);
            em.f64(41, vp.height);
            em.i16(68, vp.status);
            em.i16(69, vp.id);
            em.pt2(12, vp.view_center);
            em.pt2(13, vp.snap_base);
            em.pt2(14, vp.snap_spacing);
            em.pt2(15, vp.grid_spacing);
            em.pt3(16, vp.view_dir.to_point3());
            em.pt3(17, vp.view_target);
            em.f64(42, vp.lens_length);
            em.f64(43, vp.front_clip);
            em.f64(44, vp.back_clip);
            em.f64(45, vp.view_height);
            em.f64(50, vp.snap_angle.to_degrees());
            em.f64(51, vp.twist_angle.to_degrees());
            em.i16(72, vp.circle_zoom);
            em.i32(90, vp.flags as i32);
            if !vp.plotstyle_sheet.is_empty() { em.str(1, &vp.plotstyle_sheet); }
            em.i16(281, i16::from(vp.render_mode));
        }
        EntityKind::Solid3D(a) | EntityKind::Body(a) | EntityKind::Region(a) => {
            if r13 { em.str(100, "AcDbModelerGeometry"); }
            em.i16(70, a.version);
            if a.format == Some(AcisFormat::Sat) {
                for line in &a.sat_lines {
                    let enc = sat_crypt_line(line);
                    if enc.len() <= 255 {
                        em.str(1, &enc);
                    } else {
                        let mut rest = enc.as_str();
                        while rest.len() > 255 {
                            let (head, tail) = rest.split_at(255);
                            em.str(3, head);
                            rest = tail;
                        }
                        em.str(1, rest);
                    }
                }
            }
            if let Some(hh) = a.history_handle {
                if !hh.is_null() {
                    em.handle(350, hh);
                }
            }
        }
        EntityKind::Image(img) | EntityKind::Wipeout(img) => {
            if r13 { em.str(100, "AcDbRasterImage"); }
            em.i32(90, img.class_version);
            em.pt3(10, img.insertion_point);
            em.pt3(11, img.u_vector.to_point3());
            em.pt3(12, img.v_vector.to_point3());
            em.pt2(13, img.image_size);
            if !img.image_def_handle.is_null() { em.handle(340, img.image_def_handle); }
            em.i16(70, img.display_flags as i16);
            em.bool(280, img.clipping_enabled);
            em.i16(281, i16::from(img.brightness));
            em.i16(282, i16::from(img.contrast));
            em.i16(283, i16::from(img.fade));
            if !img.reactor_handle.is_null() { em.handle(360, img.reactor_handle); }
            em.i16(71, img.clip_boundary_type);
            if !img.clip_vertices.is_empty() {
                em.i32(91, img.clip_vertices.len() as i32);
                for v in &img.clip_vertices { em.pt2(14, *v); }
            }
        }
        EntityKind::Table(tbl) => {
            if r13 {
                em.str(100, "AcDbBlockReference");
                em.str(100, "AcDbTable");
            }
            if !tbl.block_handle.is_null() { em.handle(2, tbl.block_handle); }
            em.pt3(10, tbl.insertion_point);
            em.pt3(11, tbl.direction.to_point3());
            write_extrusion(em, tbl.normal);
            if !tbl.table_style_handle.is_null() { em.handle(342, tbl.table_style_handle); }
            em.i16(70, tbl.flow_direction);
            em.i32(91, tbl.num_rows as i32);
            em.i32(92, tbl.num_cols as i32);
            for &rh in &tbl.row_heights { em.f64(141, rh); }
            for &cw in &tbl.col_widths { em.f64(142, cw); }
            for c in &tbl.cells {
                em.i16(171, c.cell_type);
                em.str(1, &c.text);
            }
        }
        EntityKind::Shape(s) => {
            if r13 { em.str(100, "AcDbShape"); }
            if s.thickness != 0.0 { em.f64(39, s.thickness); }
            em.pt3(10, s.position);
            em.f64(40, s.size);
            em.str(2, &s.name);
            if s.rotation != 0.0 { em.f64(50, s.rotation.to_degrees()); }
            if (s.width_factor - 1.0).abs() > 1e-12 { em.f64(41, s.width_factor); }
            if s.oblique_angle != 0.0 { em.f64(51, s.oblique_angle.to_degrees()); }
            write_extrusion(em, s.extrusion);
        }
        EntityKind::Mesh(m) => {
            if r13 { em.str(100, "AcDbSubDMesh"); }
            em.i16(71, m.version);
            em.i16(72, i16::from(m.blend_crease));
            em.i32(91, m.subdivision_levels);
            em.i32(92, m.vertices.len() as i32);
            for &v in &m.vertices { em.pt3(10, v); }
            let total_face_ints: usize = m.faces.iter().map(|f| f.len() + 1).sum();
            em.i32(93, total_face_ints as i32);
            for f in &m.faces {
                em.i32(90, f.len() as i32);
                for &idx in f { em.i32(90, idx as i32); }
            }
        }
        EntityKind::Ole2Frame(o) => {
            if r13 { em.str(100, "AcDbOle2Frame"); }
            em.i16(70, o.version as i16);
            em.str(3, &o.app_name);
            em.pt3(10, o.upper_left);
            em.pt3(11, o.lower_right);
            em.i32(71, o.type_flag);
            em.i16(72, o.mode as i16);
            em.i16(73, i16::from(o.lock_aspect));
            em.i32(90, o.binary_data.len() as i32);
            em.binary_chunk(310, &o.binary_data);
        }
        EntityKind::Underlay(u) => {
            if r13 { em.str(100, "AcDbUnderlayReference"); }
            em.handle(340, u.definition_handle);
            em.pt3(10, u.insertion_point);
            em.f64(41, u.scale.x);
            em.f64(42, u.scale.y);
            em.f64(43, u.scale.z);
            em.f64(50, u.rotation.to_degrees());
            write_extrusion(em, u.extrusion);
            em.i16(280, i16::from(u.flags));
            em.i16(281, i16::from(u.contrast));
            em.i16(282, i16::from(u.fade));
            for &pt in &u.clip_boundary { em.pt2(11, pt); }
        }
        EntityKind::ProxyEntity(_) => {}
    }

    write_xdata(em, &common.xdata);
}

fn emit_seqend(em: &mut DxfEmitter, owner: &EntityCommon, seqend_h: Handle, ver: CadVersion) {
    let r13 = ver.requires_dxf_r13_structure();
    em.str(0, "SEQEND");
    if r13 {
        em.handle(5, seqend_h);
        if ver >= CadVersion::R2000 {
            em.handle(330, owner.handle);
        }
        em.str(100, "AcDbEntity");
    }
    em.str(8, &owner.layer);
}

fn write_chunked_mtext(em: &mut DxfEmitter, text: &str) {
    let mut chunks: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if cur.len() + ch.len_utf8() > 250 {
            chunks.push(std::mem::take(&mut cur));
        }
        cur.push(ch);
    }
    if chunks.is_empty() {
        em.str(1, &cur);
    } else {
        for c in &chunks {
            em.str(3, c);
        }
        em.str(1, &cur);
    }
}

fn write_hatch(em: &mut DxfEmitter, h: &HatchEntity, ver: CadVersion) {
    if ver.requires_dxf_r13_structure() {
        em.str(100, "AcDbHatch");
    }
    em.pt3(10, Point3::new(0.0, 0.0, h.elevation));
    em.pt3(210, h.extrusion.to_point3());
    em.str(2, &h.pattern_name);
    em.i16(70, i16::from(h.is_solid));
    em.i16(71, i16::from(h.associative));
    em.i32(91, h.loops.len() as i32);

    for lp in &h.loops {
        let is_poly = !lp.polyline_vertices.is_empty();
        let mut flags = lp.flags;
        if is_poly {
            flags |= 2;
        } else {
            flags &= !2;
        }
        em.i32(92, flags);
        if is_poly {
            let has_bulge = lp.polyline_vertices.iter().any(|v| v.bulge.abs() > 1e-12);
            em.i16(72, i16::from(has_bulge));
            em.i16(73, i16::from(lp.polyline_closed));
            em.i32(93, lp.polyline_vertices.len() as i32);
            for v in &lp.polyline_vertices {
                em.f64(10, v.x);
                em.f64(20, v.y);
                if has_bulge {
                    em.f64(42, v.bulge);
                }
            }
        } else {
            em.i32(93, lp.edges.len() as i32);
            for edge in &lp.edges {
                match edge {
                    HatchEdge::Line { start, end } => {
                        em.i16(72, 1);
                        em.pt2(10, *start);
                        em.pt2(11, *end);
                    }
                    HatchEdge::Arc {
                        center,
                        radius,
                        start_angle,
                        end_angle,
                        ccw,
                    } => {
                        em.i16(72, 2);
                        em.pt2(10, *center);
                        em.f64(40, *radius);
                        em.f64(50, start_angle.to_degrees());
                        em.f64(51, end_angle.to_degrees());
                        em.i16(73, i16::from(*ccw));
                    }
                    HatchEdge::Ellipse {
                        center,
                        major_axis,
                        minor_ratio,
                        start_angle,
                        end_angle,
                        ccw,
                    } => {
                        em.i16(72, 3);
                        em.pt2(10, *center);
                        em.pt2(11, *major_axis);
                        em.f64(40, *minor_ratio);
                        em.f64(50, start_angle.to_degrees());
                        em.f64(51, end_angle.to_degrees());
                        em.i16(73, i16::from(*ccw));
                    }
                    HatchEdge::Spline {
                        degree,
                        rational,
                        periodic,
                        knots,
                        control_points,
                        weights,
                        fit_points,
                        start_tangent,
                        end_tangent,
                    } => {
                        em.i16(72, 4);
                        em.i32(94, *degree);
                        em.i16(73, i16::from(*rational));
                        em.i16(74, i16::from(*periodic));
                        em.i32(95, knots.len() as i32);
                        em.i32(96, control_points.len() as i32);
                        for &k in knots { em.f64(40, k); }
                        for (idx, &cp) in control_points.iter().enumerate() {
                            em.pt2(10, cp);
                            if *rational {
                                em.f64(42, weights.get(idx).copied().unwrap_or(1.0));
                            }
                        }
                        em.i32(97, fit_points.len() as i32);
                        for &fp in fit_points { em.pt2(11, fp); }
                        if let Some(st) = start_tangent { em.pt2(12, *st); }
                        if let Some(et) = end_tangent { em.pt2(13, *et); }
                    }
                }
            }
        }
        em.i32(97, lp.source_handles.len() as i32);
        for &sh in &lp.source_handles {
            em.handle(330, sh);
        }
    }

    em.i16(75, h.hatch_style);
    em.i16(76, h.pattern_type);
    if !h.is_solid {
        em.f64(52, h.pattern_angle.to_degrees());
        em.f64(41, h.pattern_scale);
        em.i16(77, i16::from(h.double_hatch));
        em.i16(78, h.pattern_lines.len() as i16);
        for pl in &h.pattern_lines {
            em.f64(53, pl.angle.to_degrees());
            em.f64(43, pl.base_point.x);
            em.f64(44, pl.base_point.y);
            em.f64(45, pl.offset.x);
            em.f64(46, pl.offset.y);
            em.i16(79, pl.dashes.len() as i16);
            for &d in &pl.dashes { em.f64(49, d); }
        }
    }
    if h.pixel_size != 0.0 {
        em.f64(47, h.pixel_size);
    }
    em.i32(98, h.seed_points.len() as i32);
    for &sp in &h.seed_points {
        em.pt2(10, sp);
    }
    if ver.is_r2004_or_later() {
        if let Some(g) = &h.gradient {
            em.i32(450, i32::from(g.is_gradient));
            em.i32(451, g.reserved as i32);
            em.f64(460, g.angle);
            em.f64(461, g.shift);
            em.i32(452, i32::from(g.is_single_color));
            em.f64(462, g.tint);
            em.i32(453, g.colors.len() as i32);
            for (pos, col) in &g.colors {
                em.f64(463, *pos);
                em.i32(421, col.to_dxf_truecolor().unwrap_or(0));
            }
            em.str(470, &g.name);
        }
    }
}

fn write_dimension(em: &mut DxfEmitter, d: &DimensionEntity, r13: bool) {
    let c = &d.common;
    if r13 { em.str(100, "AcDbDimension"); }
    em.i16(280, i16::from(c.version));
    em.str(2, &c.block_name);
    em.pt3(10, c.definition_point);
    em.pt3(11, c.text_midpoint);
    em.pt3(12, c.insertion_point);
    em.i16(70, i16::from(c.dim_type_flags));
    em.i16(71, c.attachment_point);
    em.i16(72, c.line_spacing_style);
    em.f64(41, c.line_spacing_factor);
    if c.actual_measurement != 0.0 { em.f64(42, c.actual_measurement); }
    em.str(1, &c.user_text);
    if c.text_rotation != 0.0 { em.f64(53, c.text_rotation.to_degrees()); }
    if c.horizontal_direction != 0.0 { em.f64(51, c.horizontal_direction.to_degrees()); }
    write_extrusion(em, c.extrusion);
    em.str(3, &c.style_name);

    match &d.kind {
        DimensionKind::Rotated {
            ext_line1_start,
            ext_line2_start,
            rotation_angle,
            oblique_angle,
        } => {
            if r13 {
                em.str(100, "AcDbAlignedDimension");
            }
            em.pt3(13, *ext_line1_start);
            em.pt3(14, *ext_line2_start);
            em.f64(50, rotation_angle.to_degrees());
            if *oblique_angle != 0.0 { em.f64(52, oblique_angle.to_degrees()); }
            if r13 {
                em.str(100, "AcDbRotatedDimension");
            }
        }
        DimensionKind::Aligned {
            ext_line1_start,
            ext_line2_start,
            oblique_angle,
        } => {
            if r13 { em.str(100, "AcDbAlignedDimension"); }
            em.pt3(13, *ext_line1_start);
            em.pt3(14, *ext_line2_start);
            if *oblique_angle != 0.0 { em.f64(52, oblique_angle.to_degrees()); }
        }
        DimensionKind::Angular2Line {
            line1_start,
            line1_end,
            line2_start,
            arc_point,
        } => {
            if r13 { em.str(100, "AcDb2LineAngularDimension"); }
            em.pt3(13, *line1_start);
            em.pt3(14, *line1_end);
            em.pt3(15, *line2_start);
            em.pt3(16, *arc_point);
        }
        DimensionKind::Angular3Point {
            ext_line1_start,
            ext_line2_start,
            vertex_point,
        } => {
            if r13 { em.str(100, "AcDb3PointAngularDimension"); }
            em.pt3(13, *ext_line1_start);
            em.pt3(14, *ext_line2_start);
            em.pt3(15, *vertex_point);
        }
        DimensionKind::Diameter {
            chord_point,
            leader_length,
        } => {
            if r13 { em.str(100, "AcDbDiametricDimension"); }
            em.pt3(15, *chord_point);
            em.f64(40, *leader_length);
        }
        DimensionKind::Radius {
            chord_point,
            leader_length,
        } => {
            if r13 { em.str(100, "AcDbRadialDimension"); }
            em.pt3(15, *chord_point);
            em.f64(40, *leader_length);
        }
        DimensionKind::Ordinate {
            feature_location,
            leader_endpoint,
            ..
        } => {
            if r13 { em.str(100, "AcDbOrdinateDimension"); }
            em.pt3(13, *feature_location);
            em.pt3(14, *leader_endpoint);
        }
        DimensionKind::ArcLength {
            ext_line1_start,
            ext_line2_start,
            arc_point,
        } => {
            if r13 { em.str(100, "AcDbArcDimension"); }
            em.pt3(13, *ext_line1_start);
            em.pt3(14, *ext_line2_start);
            em.pt3(15, *arc_point);
        }
    }
}
