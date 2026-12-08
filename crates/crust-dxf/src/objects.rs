//! DXF `OBJECTS`, `THUMBNAILIMAGE`, and R2013+ `ACDSDATA` section codecs.

use crate::entities::{parse_xdata, write_xdata};
use crate::tokenizer::{DxfEmitter, DxfToken, TokenValue};
use crust_core::entities::UnderlayKind;
use crust_core::error::{Diagnostic, ReadMode, Result};
use crust_core::handle::Handle;
use crust_core::math::{Mat4, Point2, Point3, Vec3};
use crust_core::objects::*;
use crust_core::style::Color;
use crust_core::version::CadVersion;
use crust_core::Document;
use indexmap::IndexMap;

/// Reads tokens inside `SECTION / OBJECTS` up to `0 ENDSEC`.
pub fn read_objects(
    tokens: &[DxfToken],
    doc: &mut Document,
    _mode: ReadMode,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<()> {
    let mut i = 0usize;
    let mut is_first_dict = true;
    while i < tokens.len() {
        if tokens[i].code == 0 {
            let otype = tokens[i]
                .value
                .as_str()
                .unwrap_or("")
                .to_ascii_uppercase();
            i += 1;
            let start = i;
            while i < tokens.len() && tokens[i].code != 0 {
                i += 1;
            }
            let rec_tokens = &tokens[start..i];
            let obj = parse_object(&otype, rec_tokens, doc, diagnostics);
            if is_first_dict
                && matches!(obj.kind, CadObjectKind::Dictionary(_))
                && obj.common.owner_handle.is_null()
            {
                doc.root_dictionary_handle = obj.common.handle;
                is_first_dict = false;
            }
            doc.insert_object(obj);
        } else {
            i += 1;
        }
    }
    Ok(())
}

fn token_to_dxf_value(code: i32, tok: &TokenValue) -> DxfValue {
    match tok {
        TokenValue::String(s) => {
            if matches!(code, 5 | 105 | 320..=369 | 390..=399 | 480..=481 | 1005) {
                if let Some(h) = Handle::from_hex(s) {
                    return DxfValue::Handle(h);
                }
            }
            DxfValue::String(s.clone())
        }
        TokenValue::Int16(v) => DxfValue::Int16(*v),
        TokenValue::Int32(v) => DxfValue::Int32(*v),
        TokenValue::Int64(v) => DxfValue::Int64(*v),
        TokenValue::Real(v) => DxfValue::Real(*v),
        TokenValue::Bool(b) => DxfValue::Bool(*b),
        TokenValue::Binary(b) => DxfValue::Binary(b.clone()),
    }
}

fn split_obj_xdata(tokens: &[DxfToken]) -> (&[DxfToken], crust_core::xdata::ExtendedData) {
    if let Some(pos) = tokens.iter().position(|t| t.code == 1001) {
        (&tokens[..pos], parse_xdata(&tokens[pos..]))
    } else {
        (tokens, Default::default())
    }
}

fn opt_f64(t: &[DxfToken], code: i32) -> Option<f64> {
    t.iter().find(|x| x.code == code).and_then(|x| x.value.as_f64())
}
fn opt_i32(t: &[DxfToken], code: i32) -> Option<i32> {
    t.iter().find(|x| x.code == code).and_then(|x| x.value.as_i32())
}
fn opt_str(t: &[DxfToken], code: i32) -> Option<String> {
    t.iter().find(|x| x.code == code).map(|x| x.value.clone().into_string())
}
fn opt_handle(t: &[DxfToken], code: i32) -> Handle {
    t.iter()
        .find(|x| x.code == code)
        .and_then(|x| x.value.as_str())
        .and_then(Handle::from_hex)
        .unwrap_or(Handle::NULL)
}

fn parse_object(
    otype: &str,
    tokens: &[DxfToken],
    doc: &mut Document,
    diagnostics: &mut Vec<Diagnostic>,
) -> CadObject {
    let (body, xdata) = split_obj_xdata(tokens);
    let mut common = CadObjectCommon {
        xdata,
        ..Default::default()
    };
    let mut in_reactors = false;
    let mut in_xdic = false;
    let mut seen_first_handle = false;

    for t in body {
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
            5 if !seen_first_handle => {
                seen_first_handle = true;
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
            _ => {}
        }
    }
    if common.handle.is_null() {
        common.handle = doc.handles.alloc();
    }

    let kind = match otype {
        "DICTIONARY" => CadObjectKind::Dictionary(parse_dictionary(body, doc)),
        "ACDBDICTIONARYWDFLT" => {
            let dictionary = parse_dictionary(body, doc);
            let default_handle = opt_handle(body, 340);
            doc.handles.observe(default_handle);
            CadObjectKind::DictionaryWithDefault(DictionaryWithDefaultObject {
                dictionary,
                default_handle,
            })
        }
        "XRECORD" => {
            let cloning = opt_i32(body, 280).unwrap_or(1) as u16;
            let payload_start = body
                .iter()
                .position(|t| t.code == 100 && t.value.as_str() == Some("AcDbXrecord"))
                .map(|p| {
                    let mut k = p + 1;
                    if k < body.len() && body[k].code == 280 {
                        k += 1;
                    }
                    k
                })
                .unwrap_or(0);
            let entries = body[payload_start..]
                .iter()
                .filter(|t| t.code != 100)
                .map(|t| GroupPair::new(t.code, token_to_dxf_value(t.code, &t.value)))
                .collect();
            CadObjectKind::XRecord(XRecordObject {
                duplicate_cloning: cloning,
                entries,
            })
        }
        "ACDBPLACEHOLDER" => CadObjectKind::Placeholder,
        "PLOTSETTINGS" => CadObjectKind::PlotSettings(parse_plot_settings(body, doc)),
        "LAYOUT" => {
            let ps = parse_plot_settings(body, doc);
            let sub = body
                .iter()
                .position(|t| t.code == 100 && t.value.as_str() == Some("AcDbLayout"))
                .map(|p| &body[p + 1..])
                .unwrap_or(body);
            let lay = LayoutObject {
                plot_settings: ps,
                name: opt_str(sub, 1).unwrap_or_default(),
                control_flags: opt_i32(sub, 70).unwrap_or(1) as i16,
                tab_order: opt_i32(sub, 71).unwrap_or(0),
                limmin: Point2::new(opt_f64(sub, 10).unwrap_or(0.0), opt_f64(sub, 20).unwrap_or(0.0)),
                limmax: Point2::new(opt_f64(sub, 11).unwrap_or(12.0), opt_f64(sub, 21).unwrap_or(9.0)),
                insbase: Point3::new(
                    opt_f64(sub, 12).unwrap_or(0.0),
                    opt_f64(sub, 22).unwrap_or(0.0),
                    opt_f64(sub, 32).unwrap_or(0.0),
                ),
                extmin: Point3::new(
                    opt_f64(sub, 14).unwrap_or(1e20),
                    opt_f64(sub, 24).unwrap_or(1e20),
                    opt_f64(sub, 34).unwrap_or(1e20),
                ),
                extmax: Point3::new(
                    opt_f64(sub, 15).unwrap_or(-1e20),
                    opt_f64(sub, 25).unwrap_or(-1e20),
                    opt_f64(sub, 35).unwrap_or(-1e20),
                ),
                elevation: opt_f64(sub, 146).unwrap_or(0.0),
                ucs_origin: Point3::new(
                    opt_f64(sub, 13).unwrap_or(0.0),
                    opt_f64(sub, 23).unwrap_or(0.0),
                    opt_f64(sub, 33).unwrap_or(0.0),
                ),
                ucs_xdir: Vec3::new(
                    opt_f64(sub, 16).unwrap_or(1.0),
                    opt_f64(sub, 26).unwrap_or(0.0),
                    opt_f64(sub, 36).unwrap_or(0.0),
                ),
                ucs_ydir: Vec3::new(
                    opt_f64(sub, 17).unwrap_or(0.0),
                    opt_f64(sub, 27).unwrap_or(1.0),
                    opt_f64(sub, 37).unwrap_or(0.0),
                ),
                ucs_ortho_type: opt_i32(sub, 76).unwrap_or(0) as i16,
                block_record_handle: opt_handle(sub, 330),
                last_viewport_handle: opt_handle(sub, 331),
                ucs_handle: opt_handle(sub, 345),
                base_ucs_handle: opt_handle(sub, 346),
            };
            CadObjectKind::Layout(lay)
        }
        "MLINESTYLE" => CadObjectKind::MLineStyle(parse_mlinestyle(body)),
        "GROUP" => CadObjectKind::Group(GroupObject {
            description: opt_str(body, 300).unwrap_or_default(),
            unnamed: opt_i32(body, 70).unwrap_or(0) != 0,
            selectable: opt_i32(body, 71).unwrap_or(1) != 0,
            entity_handles: body
                .iter()
                .filter(|t| t.code == 340)
                .filter_map(|t| t.value.as_str().and_then(Handle::from_hex))
                .collect(),
        }),
        "DICTIONARYVAR" => CadObjectKind::DictionaryVar(DictionaryVarObject {
            schema: opt_i32(body, 280).unwrap_or(0) as u8,
            value: opt_str(body, 1).unwrap_or_default(),
        }),
        "SORTENTSTABLE" => {
            let sub_idx = body
                .iter()
                .position(|t| t.code == 100 && t.value.as_str() == Some("AcDbSortentsTable"))
                .unwrap_or(0);
            let sub = &body[sub_idx..];
            let block_handle = opt_handle(sub, 330);
            let mut entries = Vec::new();
            let mut cur_ent: Option<Handle> = None;
            for t in sub {
                if t.code == 331 {
                    cur_ent = t.value.as_str().and_then(Handle::from_hex);
                } else if t.code == 5 {
                    if let (Some(eh), Some(sh)) = (cur_ent.take(), t.value.as_str().and_then(Handle::from_hex)) {
                        doc.handles.observe(sh);
                        doc.handles.observe(eh);
                        entries.push((sh, eh));
                    }
                }
            }
            CadObjectKind::SortEntsTable(SortEntsTableObject {
                block_handle,
                entries,
            })
        }
        "IMAGEDEF" => CadObjectKind::ImageDef(ImageDefObject {
            class_version: opt_i32(body, 90).unwrap_or(0),
            file_path: opt_str(body, 1).unwrap_or_default(),
            image_size: Point2::new(opt_f64(body, 10).unwrap_or(1.0), opt_f64(body, 20).unwrap_or(1.0)),
            pixel_size: Point2::new(opt_f64(body, 11).unwrap_or(1.0), opt_f64(body, 21).unwrap_or(1.0)),
            loaded: opt_i32(body, 280).unwrap_or(1) != 0,
            resolution_units: opt_i32(body, 281).unwrap_or(0) as i16,
        }),
        "IMAGEDEF_REACTOR" => CadObjectKind::ImageDefReactor(ImageDefReactorObject {
            class_version: opt_i32(body, 90).unwrap_or(2),
            image_handle: opt_handle(body, 330),
        }),
        "PDFDEFINITION" => CadObjectKind::UnderlayDefinition(UnderlayDefinitionObject {
            kind: UnderlayKind::Pdf,
            file_path: opt_str(body, 1).unwrap_or_default(),
            item_name: opt_str(body, 2).unwrap_or_default(),
        }),
        "DWFDEFINITION" => CadObjectKind::UnderlayDefinition(UnderlayDefinitionObject {
            kind: UnderlayKind::Dwf,
            file_path: opt_str(body, 1).unwrap_or_default(),
            item_name: opt_str(body, 2).unwrap_or_default(),
        }),
        "DGNDEFINITION" => CadObjectKind::UnderlayDefinition(UnderlayDefinitionObject {
            kind: UnderlayKind::Dgn,
            file_path: opt_str(body, 1).unwrap_or_default(),
            item_name: opt_str(body, 2).unwrap_or_default(),
        }),
        "SPATIAL_FILTER" => {
            let mut pts = Vec::new();
            let mut cx: Option<f64> = None;
            let mut reals40 = Vec::new();
            for t in body {
                match t.code {
                    10 => cx = t.value.as_f64(),
                    20 => if let Some(x) = cx.take() {
                        pts.push(Point2::new(x, t.value.as_f64().unwrap_or(0.0)));
                    },
                    40 => if let Some(v) = t.value.as_f64() { reals40.push(v); },
                    _ => {}
                }
            }
            let mat_inv = if reals40.len() >= 12 {
                Mat4::from_row_major([
                    reals40[0], reals40[1], reals40[2], reals40[3],
                    reals40[4], reals40[5], reals40[6], reals40[7],
                    reals40[8], reals40[9], reals40[10], reals40[11],
                    0.0, 0.0, 0.0, 1.0,
                ])
            } else {
                Mat4::IDENTITY
            };
            CadObjectKind::SpatialFilter(SpatialFilterObject {
                clip_points: pts,
                extrusion: Vec3::new(
                    opt_f64(body, 210).unwrap_or(0.0),
                    opt_f64(body, 220).unwrap_or(0.0),
                    opt_f64(body, 230).unwrap_or(1.0),
                ),
                origin: Point3::new(
                    opt_f64(body, 11).unwrap_or(0.0),
                    opt_f64(body, 21).unwrap_or(0.0),
                    opt_f64(body, 31).unwrap_or(0.0),
                ),
                display_boundary: opt_i32(body, 71).unwrap_or(1) != 0,
                front_clip: opt_f64(body, 40),
                back_clip: opt_f64(body, 41),
                inverse_matrix: mat_inv,
                transform_matrix: Mat4::IDENTITY,
            })
        }
        "SCALE" => CadObjectKind::Scale(ScaleObject {
            name: opt_str(body, 300).unwrap_or_else(|| "1:1".to_string()),
            paper_units: opt_f64(body, 140).unwrap_or(1.0),
            drawing_units: opt_f64(body, 141).unwrap_or(1.0),
            is_unit_scale: opt_i32(body, 290).unwrap_or(0) != 0,
        }),
        "MLEADERSTYLE" => CadObjectKind::MLeaderStyle(MLeaderStyleObject {
            name: opt_str(body, 3).unwrap_or_else(|| "Standard".to_string()),
            content_type: opt_i32(body, 170).unwrap_or(2) as i16,
            leader_type: opt_i32(body, 173).unwrap_or(1) as i16,
            arrow_size: opt_f64(body, 43).unwrap_or(0.18),
            text_style_handle: opt_handle(body, 342),
            text_height: opt_f64(body, 45).unwrap_or(0.18),
            dogleg_length: opt_f64(body, 40).unwrap_or(0.36),
            scale: opt_f64(body, 142).unwrap_or(1.0),
            ..Default::default()
        }),
        "TABLESTYLE" => CadObjectKind::TableStyle(TableStyleObject {
            name: opt_str(body, 3).unwrap_or_else(|| "Standard".to_string()),
            description: String::new(),
            flow_direction: opt_i32(body, 70).unwrap_or(0) as i16,
            flags: opt_i32(body, 71).unwrap_or(0) as i16,
            horz_margin: opt_f64(body, 40).unwrap_or(0.06),
            vert_margin: opt_f64(body, 41).unwrap_or(0.06),
            properties: Vec::new(),
        }),
        "MATERIAL" => CadObjectKind::Material(MaterialObject {
            name: opt_str(body, 1).unwrap_or_default(),
            description: opt_str(body, 2).unwrap_or_default(),
            properties: Vec::new(),
        }),
        "VISUALSTYLE" => CadObjectKind::VisualStyle(VisualStyleObject {
            description: opt_str(body, 2).unwrap_or_default(),
            style_type: opt_i32(body, 70).unwrap_or(0) as i16,
            properties: Vec::new(),
        }),
        other => {
            diagnostics.push(
                Diagnostic::info("DXF_PROXY_OBJECT", format!("preserved custom object '{other}'"))
                    .with_location(common.handle.to_hex()),
            );
            CadObjectKind::ProxyObject(ProxyObjectData {
                dxf_name: other.to_string(),
                orig_data_format_is_dxf: true,
                raw_dxf_pairs: tokens
                    .iter()
                    .map(|t| GroupPair::new(t.code, token_to_dxf_value(t.code, &t.value)))
                    .collect(),
                ..Default::default()
            })
        }
    };

    CadObject { common, kind }
}

fn parse_dictionary(tokens: &[DxfToken], doc: &mut Document) -> DictionaryObject {
    let mut entries = IndexMap::new();
    let mut last_key: Option<String> = None;
    let mut hard_owner = false;
    let mut cloning = 1u16;
    for t in tokens {
        match t.code {
            280 => hard_owner = t.value.as_bool().unwrap_or(false),
            281 => cloning = t.value.as_i32().unwrap_or(1) as u16,
            3 => last_key = Some(t.value.clone().into_string()),
            350 | 360 => {
                if let Some(k) = last_key.take() {
                    if let Some(h) = t.value.as_str().and_then(Handle::from_hex) {
                        doc.handles.observe(h);
                        entries.insert(k, h);
                    }
                }
            }
            _ => {}
        }
    }
    DictionaryObject {
        hard_owner,
        duplicate_cloning: cloning,
        entries,
    }
}

fn parse_plot_settings(t: &[DxfToken], doc: &mut Document) -> PlotSettingsObject {
    let sh_h = opt_handle(t, 333);
    doc.handles.observe(sh_h);
    PlotSettingsObject {
        page_setup_name: opt_str(t, 1).unwrap_or_default(),
        printer_name: opt_str(t, 2).unwrap_or_else(|| "none_device".to_string()),
        paper_size: opt_str(t, 4).unwrap_or_else(|| "ANSI_expand_A_(8.50_x_11.00_Inches)".to_string()),
        plot_view_name: opt_str(t, 6).unwrap_or_default(),
        left_margin: opt_f64(t, 40).unwrap_or(7.5),
        bottom_margin: opt_f64(t, 41).unwrap_or(20.0),
        right_margin: opt_f64(t, 42).unwrap_or(7.5),
        top_margin: opt_f64(t, 43).unwrap_or(20.0),
        paper_width: opt_f64(t, 44).unwrap_or(215.9),
        paper_height: opt_f64(t, 45).unwrap_or(279.4),
        plot_origin: Point2::new(opt_f64(t, 46).unwrap_or(0.0), opt_f64(t, 47).unwrap_or(0.0)),
        window_min: Point2::new(opt_f64(t, 48).unwrap_or(0.0), opt_f64(t, 49).unwrap_or(0.0)),
        window_max: Point2::new(opt_f64(t, 140).unwrap_or(0.0), opt_f64(t, 141).unwrap_or(0.0)),
        scale_numerator: opt_f64(t, 142).unwrap_or(1.0),
        scale_denominator: opt_f64(t, 143).unwrap_or(1.0),
        flags: opt_i32(t, 70).unwrap_or(688),
        paper_units: opt_i32(t, 72).unwrap_or(0) as i16,
        plot_rotation: opt_i32(t, 73).unwrap_or(0) as i16,
        plot_type: opt_i32(t, 74).unwrap_or(5) as i16,
        current_style_sheet: opt_str(t, 7).unwrap_or_default(),
        standard_scale_type: opt_i32(t, 75).unwrap_or(16) as i16,
        shade_plot_mode: opt_i32(t, 76).unwrap_or(0) as i16,
        shade_plot_res_level: opt_i32(t, 77).unwrap_or(2) as i16,
        shade_plot_custom_dpi: opt_i32(t, 78).unwrap_or(300) as i16,
        paper_image_origin: Point2::new(opt_f64(t, 148).unwrap_or(0.0), opt_f64(t, 149).unwrap_or(0.0)),
        shade_plot_handle: sh_h,
    }
}

fn parse_mlinestyle(t: &[DxfToken]) -> MLineStyleObject {
    let mut elements = Vec::new();
    let mut cur: Option<MLineStyleElement> = None;
    for tok in t {
        match tok.code {
            49 => {
                if let Some(el) = cur.take() {
                    elements.push(el);
                }
                cur = Some(MLineStyleElement {
                    offset: tok.value.as_f64().unwrap_or(0.0),
                    ..Default::default()
                });
            }
            62 => if let Some(el) = &mut cur {
                el.color = Color::from_dxf_aci(tok.value.as_i32().unwrap_or(256) as i16);
            },
            6 => if let Some(el) = &mut cur {
                el.linetype_name = tok.value.clone().into_string();
            },
            _ => {}
        }
    }
    if let Some(el) = cur {
        elements.push(el);
    }
    MLineStyleObject {
        name: opt_str(t, 2).unwrap_or_else(|| "STANDARD".to_string()),
        flags: opt_i32(t, 70).unwrap_or(0) as i16,
        description: opt_str(t, 3).unwrap_or_default(),
        fill_color: Color::from_dxf_aci(opt_i32(t, 62).unwrap_or(256) as i16),
        start_angle: opt_f64(t, 51).unwrap_or(90.0).to_radians(),
        end_angle: opt_f64(t, 52).unwrap_or(90.0).to_radians(),
        elements,
    }
}

/// Reads `SECTION / THUMBNAILIMAGE`.
pub fn read_thumbnail_image(tokens: &[DxfToken], doc: &mut Document) {
    let mut data = Vec::new();
    for t in tokens {
        if t.code == 310 {
            if let Some(b) = t.value.as_bytes() {
                data.extend_from_slice(&b);
            }
        }
    }
    if !data.is_empty() {
        doc.preview.bmp_data = Some(data);
    }
}

/// Reads R2013+ `SECTION / ACDSDATA`.
pub fn read_acds_data(tokens: &[DxfToken], doc: &mut Document) {
    let mut i = 0usize;
    while i < tokens.len() {
        if tokens[i].code == 0 && tokens[i].value.as_str() == Some("ACDSRECORD") {
            i += 1;
            let mut rec = AcDsRecord::default();
            while i < tokens.len() && tokens[i].code != 0 {
                let t = &tokens[i];
                match t.code {
                    1 => rec.schema_name = t.value.clone().into_string(),
                    320 => {
                        if let Some(h) = t.value.as_str().and_then(Handle::from_hex) {
                            doc.handles.observe(h);
                            rec.entity_handle = h;
                        }
                    }
                    310 => {
                        if let Some(b) = t.value.as_bytes() {
                            rec.asm_data.extend_from_slice(&b);
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            doc.acds.records.push(rec);
        } else {
            i += 1;
        }
    }
}

/// Emits `SECTION / OBJECTS` (`R13+`).
pub fn write_objects(em: &mut DxfEmitter, doc: &Document) {
    let ver = doc.version();
    if !ver.requires_dxf_r13_structure() {
        return;
    }
    em.str(0, "SECTION");
    em.str(2, "OBJECTS");

    for obj in doc.all_objects() {
        write_cad_object(em, obj, ver);
    }

    em.str(0, "ENDSEC");
}

fn write_cad_object(em: &mut DxfEmitter, obj: &CadObject, ver: CadVersion) {
    let type_name = match &obj.kind {
        CadObjectKind::ProxyObject(p) if !p.dxf_name.is_empty() => p.dxf_name.as_str(),
        other => other.type_name(),
    };
    em.str(0, type_name);
    em.handle(5, obj.common.handle);
    if !obj.common.reactors.is_empty() {
        em.str(102, "{ACAD_REACTORS");
        for &rh in &obj.common.reactors {
            em.handle(330, rh);
        }
        em.str(102, "}");
    }
    if !obj.common.xdic_handle.is_null() {
        em.str(102, "{ACAD_XDICTIONARY");
        em.handle(360, obj.common.xdic_handle);
        em.str(102, "}");
    }
    em.handle(330, obj.common.owner_handle);

    match &obj.kind {
        CadObjectKind::Dictionary(d) => write_dictionary_body(em, d, ver),
        CadObjectKind::DictionaryWithDefault(d) => {
            write_dictionary_body(em, &d.dictionary, ver);
            em.str(100, "AcDbDictionaryWithDefault");
            em.handle(340, d.default_handle);
        }
        CadObjectKind::XRecord(xr) => {
            em.str(100, "AcDbXrecord");
            em.i16(280, xr.duplicate_cloning as i16);
            for p in &xr.entries {
                emit_group_pair(em, p);
            }
        }
        CadObjectKind::Placeholder => {
            em.str(100, "AcDbPlaceHolder");
        }
        CadObjectKind::PlotSettings(ps) => {
            write_plot_settings_body(em, ps);
        }
        CadObjectKind::Layout(lay) => {
            write_plot_settings_body(em, &lay.plot_settings);
            em.str(100, "AcDbLayout");
            em.str(1, &lay.name);
            em.i16(70, lay.control_flags);
            em.i16(71, lay.tab_order as i16);
            em.pt2(10, lay.limmin);
            em.pt2(11, lay.limmax);
            em.pt3(12, lay.insbase);
            em.pt3(14, lay.extmin);
            em.pt3(15, lay.extmax);
            em.f64(146, lay.elevation);
            em.pt3(13, lay.ucs_origin);
            em.pt3(16, lay.ucs_xdir.to_point3());
            em.pt3(17, lay.ucs_ydir.to_point3());
            em.i16(76, lay.ucs_ortho_type);
            em.handle(330, lay.block_record_handle);
            if !lay.last_viewport_handle.is_null() {
                em.handle(331, lay.last_viewport_handle);
            }
        }
        CadObjectKind::MLineStyle(ml) => {
            em.str(100, "AcDbMlineStyle");
            em.str(2, &ml.name);
            em.i16(70, ml.flags);
            em.str(3, &ml.description);
            em.i16(62, ml.fill_color.to_dxf_aci());
            em.f64(51, ml.start_angle.to_degrees());
            em.f64(52, ml.end_angle.to_degrees());
            em.i16(71, ml.elements.len() as i16);
            for el in &ml.elements {
                em.f64(49, el.offset);
                em.i16(62, el.color.to_dxf_aci());
                em.str(6, &el.linetype_name);
            }
        }
        CadObjectKind::Group(g) => {
            em.str(100, "AcDbGroup");
            em.str(300, &g.description);
            em.i16(70, i16::from(g.unnamed));
            em.i16(71, i16::from(g.selectable));
            for &eh in &g.entity_handles {
                em.handle(340, eh);
            }
        }
        CadObjectKind::DictionaryVar(dv) => {
            em.str(100, "DictionaryVariables");
            em.i16(280, i16::from(dv.schema));
            em.str(1, &dv.value);
        }
        CadObjectKind::SortEntsTable(se) => {
            em.str(100, "AcDbSortentsTable");
            em.handle(330, se.block_handle);
            for &(sh, eh) in &se.entries {
                em.handle(331, eh);
                em.handle(5, sh);
            }
        }
        CadObjectKind::ImageDef(id) => {
            em.str(100, "AcDbRasterImageDef");
            em.i32(90, id.class_version);
            em.str(1, &id.file_path);
            em.pt2(10, id.image_size);
            em.pt2(11, id.pixel_size);
            em.bool(280, id.loaded);
            em.i16(281, id.resolution_units);
        }
        CadObjectKind::ImageDefReactor(ir) => {
            em.str(100, "AcDbRasterImageDefReactor");
            em.i32(90, ir.class_version);
            em.handle(330, ir.image_handle);
        }
        CadObjectKind::UnderlayDefinition(ud) => {
            em.str(100, "AcDbUnderlayDefinition");
            em.str(1, &ud.file_path);
            em.str(2, &ud.item_name);
        }
        CadObjectKind::SpatialFilter(sf) => {
            em.str(100, "AcDbFilter");
            em.str(100, "AcDbSpatialFilter");
            em.i16(70, sf.clip_points.len() as i16);
            for &p in &sf.clip_points {
                em.pt2(10, p);
            }
            em.pt3(210, sf.extrusion.to_point3());
            em.pt3(11, sf.origin);
            em.i16(71, i16::from(sf.display_boundary));
        }
        CadObjectKind::Scale(sc) => {
            em.str(100, "AcDbScale");
            em.str(300, &sc.name);
            em.f64(140, sc.paper_units);
            em.f64(141, sc.drawing_units);
            em.bool(290, sc.is_unit_scale);
        }
        CadObjectKind::MLeaderStyle(ms) => {
            em.str(100, "AcDbMLeaderStyle");
            em.str(3, &ms.name);
            em.i16(170, ms.content_type);
            em.i16(173, ms.leader_type);
            em.f64(43, ms.arrow_size);
            em.f64(45, ms.text_height);
            em.f64(40, ms.dogleg_length);
            em.f64(142, ms.scale);
            if !ms.text_style_handle.is_null() {
                em.handle(342, ms.text_style_handle);
            }
        }
        CadObjectKind::TableStyle(ts) => {
            em.str(100, "AcDbTableStyle");
            em.str(3, &ts.name);
            em.i16(70, ts.flow_direction);
            em.i16(71, ts.flags);
            em.f64(40, ts.horz_margin);
            em.f64(41, ts.vert_margin);
        }
        CadObjectKind::Material(mat) => {
            em.str(100, "AcDbMaterial");
            em.str(1, &mat.name);
            em.str(2, &mat.description);
        }
        CadObjectKind::VisualStyle(vs) => {
            em.str(100, "AcDbVisualStyle");
            em.str(2, &vs.description);
            em.i16(70, vs.style_type);
        }
        CadObjectKind::ProxyObject(p) => {
            for pair in &p.raw_dxf_pairs {
                if !matches!(pair.code, 0 | 5 | 330 | 1001..=1071) {
                    emit_group_pair(em, pair);
                }
            }
        }
    }
    write_xdata(em, &obj.common.xdata);
}

fn write_dictionary_body(em: &mut DxfEmitter, d: &DictionaryObject, ver: CadVersion) {
    em.str(100, "AcDbDictionary");
    if ver >= CadVersion::R2000 {
        em.i16(280, i16::from(d.hard_owner));
    }
    em.i16(281, d.duplicate_cloning as i16);
    for (k, &h) in &d.entries {
        em.str(3, k);
        em.handle(350, h);
    }
}

fn write_plot_settings_body(em: &mut DxfEmitter, ps: &PlotSettingsObject) {
    em.str(100, "AcDbPlotSettings");
    em.str(1, &ps.page_setup_name);
    em.str(2, &ps.printer_name);
    em.str(4, &ps.paper_size);
    em.str(6, &ps.plot_view_name);
    em.f64(40, ps.left_margin);
    em.f64(41, ps.bottom_margin);
    em.f64(42, ps.right_margin);
    em.f64(43, ps.top_margin);
    em.f64(44, ps.paper_width);
    em.f64(45, ps.paper_height);
    em.pt2(46, ps.plot_origin);
    em.pt2(48, ps.window_min);
    em.pt2(140, ps.window_max);
    em.f64(142, ps.scale_numerator);
    em.f64(143, ps.scale_denominator);
    em.i16(70, ps.flags as i16);
    em.i16(72, ps.paper_units);
    em.i16(73, ps.plot_rotation);
    em.i16(74, ps.plot_type);
    em.str(7, &ps.current_style_sheet);
    em.i16(75, ps.standard_scale_type);
    em.i16(76, ps.shade_plot_mode);
    em.i16(77, ps.shade_plot_res_level);
    em.i16(78, ps.shade_plot_custom_dpi);
    em.pt2(148, ps.paper_image_origin);
}

fn emit_group_pair(em: &mut DxfEmitter, pair: &GroupPair) {
    match &pair.value {
        DxfValue::String(s) => em.str(pair.code, s),
        DxfValue::Int16(v) => em.i16(pair.code, *v),
        DxfValue::Int32(v) => em.i32(pair.code, *v),
        DxfValue::Int64(v) => em.i64(pair.code, *v),
        DxfValue::Real(v) => em.f64(pair.code, *v),
        DxfValue::Bool(b) => em.bool(pair.code, *b),
        DxfValue::Handle(h) => em.handle(pair.code, *h),
        DxfValue::Binary(b) => em.binary_chunk(pair.code, b),
    }
}

/// Emits `SECTION / THUMBNAILIMAGE` when BMP preview data exists.
pub fn write_thumbnail_image(em: &mut DxfEmitter, doc: &Document) {
    if let Some(bmp) = &doc.preview.bmp_data {
        if !bmp.is_empty() {
            em.str(0, "SECTION");
            em.str(2, "THUMBNAILIMAGE");
            em.i32(90, bmp.len() as i32);
            em.binary_chunk(310, bmp);
            em.str(0, "ENDSEC");
        }
    }
}

/// Emits R2013+ `SECTION / ACDSDATA` when DataStorage records exist.
pub fn write_acds_data(em: &mut DxfEmitter, doc: &Document) {
    if doc.version() < CadVersion::R2013 || doc.acds.records.is_empty() {
        return;
    }
    em.str(0, "SECTION");
    em.str(2, "ACDSDATA");
    for rec in &doc.acds.records {
        em.str(0, "ACDSRECORD");
        em.str(1, &rec.schema_name);
        if !rec.entity_handle.is_null() {
            em.handle(320, rec.entity_handle);
        }
        if !rec.asm_data.is_empty() {
            em.i32(94, rec.asm_data.len() as i32);
            em.binary_chunk(310, &rec.asm_data);
        }
    }
    em.str(0, "ENDSEC");
}
