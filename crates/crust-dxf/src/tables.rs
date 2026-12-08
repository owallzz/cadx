//! DXF `TABLES` section reader and writer for all 9 AutoCAD symbol tables.

use crate::entities::{parse_xdata, write_xdata};
use crate::tokenizer::{DxfEmitter, DxfToken};
use crust_core::error::Result;
use crust_core::handle::Handle;
use crust_core::header::DimVars;
use crust_core::style::{Color, LineWeight};
use crust_core::tables::*;
use crust_core::version::CadVersion;
use crust_core::Document;

/// Reads tokens inside `SECTION / TABLES` up to `0 ENDSEC`.
pub fn read_tables(tokens: &[DxfToken], doc: &mut Document) -> Result<()> {
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = &tokens[i];
        if tok.code == 0 && tok.value.as_str() == Some("TABLE") {
            i += 1;
            let table_start = i;
            let mut table_name = String::new();
            let mut table_handle = Handle::NULL;
            let mut header_end = table_start;
            while header_end < tokens.len() && tokens[header_end].code != 0 {
                let t = &tokens[header_end];
                match t.code {
                    2 => table_name = t.value.clone().into_string().to_ascii_uppercase(),
                    5 | 105 => {
                        if let Some(h) = t.value.as_str().and_then(Handle::from_hex) {
                            table_handle = h;
                            doc.handles.observe(h);
                        }
                    }
                    _ => {}
                }
                header_end += 1;
            }
            i = header_end;

            // Assign table handle before reading records
            set_table_control_handle(doc, &table_name, table_handle);

            while i < tokens.len() {
                if tokens[i].code == 0 {
                    let rec_type = tokens[i].value.as_str().unwrap_or("");
                    if rec_type.eq_ignore_ascii_case("ENDTAB") {
                        i += 1;
                        break;
                    }
                    i += 1;
                    let rec_start = i;
                    while i < tokens.len() && tokens[i].code != 0 {
                        i += 1;
                    }
                    let rec_tokens = &tokens[rec_start..i];
                    read_table_record(&table_name, rec_tokens, doc);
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

fn set_table_control_handle(doc: &mut Document, name: &str, mut h: Handle) {
    if h.is_null() {
        h = doc.handles.alloc();
    }
    match name {
        "BLOCK_RECORD" => doc.blocks.handle = h,
        "LAYER" => doc.layers.handle = h,
        "STYLE" => doc.text_styles.handle = h,
        "LTYPE" => doc.linetypes.handle = h,
        "VIEW" => doc.views.handle = h,
        "UCS" => doc.ucs_table.handle = h,
        "VPORT" => doc.vports.handle = h,
        "APPID" => doc.app_ids.handle = h,
        "DIMSTYLE" => doc.dim_styles.handle = h,
        _ => {}
    }
}

fn alloc_or_observe_handle(doc: &mut Document, tokens: &[DxfToken]) -> Handle {
    for t in tokens {
        if matches!(t.code, 5 | 105) {
            if let Some(h) = t.value.as_str().and_then(Handle::from_hex) {
                if !h.is_null() {
                    doc.handles.observe(h);
                    return h;
                }
            }
        }
    }
    doc.handles.alloc()
}

fn read_table_record(table_name: &str, tokens: &[DxfToken], doc: &mut Document) {
    let h = alloc_or_observe_handle(doc, tokens);
    let (body, xdata) = split_xdata(tokens);
    let owner = body
        .iter()
        .find(|t| t.code == 330)
        .and_then(|t| t.value.as_str())
        .and_then(Handle::from_hex)
        .unwrap_or(Handle::NULL);

    match table_name {
        "BLOCK_RECORD" => {
            let mut r = BlockRecord {
                handle: h,
                owner_handle: owner,
                xdata,
                ..Default::default()
            };
            for t in body {
                match t.code {
                    2 => r.name = t.value.clone().into_string(),
                    70 => r.insert_units = t.value.as_i32().unwrap_or(0) as i16,
                    280 => r.explodable = t.value.as_bool().unwrap_or(true),
                    281 => r.scalability = t.value.as_i32().unwrap_or(1) as u8,
                    340 => {
                        if let Some(lh) = t.value.as_str().and_then(Handle::from_hex) {
                            r.layout_handle = lh;
                        }
                    }
                    310 => {
                        if let Some(bytes) = t.value.as_bytes() {
                            r.preview_icon.extend_from_slice(&bytes);
                        }
                    }
                    _ => {}
                }
            }
            if !r.name.is_empty() {
                doc.blocks.insert(r);
            }
        }
        "LAYER" => {
            let mut r = Layer {
                handle: h,
                owner_handle: owner,
                xdata,
                ..Default::default()
            };
            let mut true_color: Option<Color> = None;
            for t in body {
                match t.code {
                    2 => r.name = t.value.clone().into_string(),
                    6 => r.linetype_name = t.value.clone().into_string(),
                    62 => {
                        let v = t.value.as_i32().unwrap_or(7) as i16;
                        r.is_on = v >= 0;
                        r.color = Color::from_dxf_aci(v);
                    }
                    70 => {
                        let fl = t.value.as_i32().unwrap_or(0) as u16;
                        r.flags = fl;
                        r.is_frozen = (fl & 1) != 0;
                        r.is_frozen_in_new_vp = (fl & 2) != 0;
                        r.is_locked = (fl & 4) != 0;
                    }
                    290 => r.plottable = t.value.as_bool().unwrap_or(true),
                    370 => r.lineweight = LineWeight::from_dxf_i16(t.value.as_i32().unwrap_or(-3) as i16),
                    390 => {
                        if let Some(ph) = t.value.as_str().and_then(Handle::from_hex) {
                            r.plotstyle_handle = ph;
                        }
                    }
                    347 => {
                        if let Some(mh) = t.value.as_str().and_then(Handle::from_hex) {
                            r.material_handle = mh;
                        }
                    }
                    420 => {
                        if let Some(v) = t.value.as_i32() {
                            true_color = Some(Color::from_dxf_truecolor(v));
                        }
                    }
                    _ => {}
                }
            }
            if let Some(tc) = true_color {
                r.color = tc;
            }
            if !r.name.is_empty() {
                doc.layers.insert(r);
            }
        }
        "STYLE" => {
            let mut r = TextStyle {
                handle: h,
                owner_handle: owner,
                xdata,
                ..Default::default()
            };
            for t in body {
                match t.code {
                    2 => r.name = t.value.clone().into_string(),
                    3 => r.font_file = t.value.clone().into_string(),
                    4 => r.bigfont_file = t.value.clone().into_string(),
                    40 => r.fixed_height = t.value.as_f64().unwrap_or(0.0),
                    41 => r.width_factor = t.value.as_f64().unwrap_or(1.0),
                    42 => r.last_height = t.value.as_f64().unwrap_or(0.2),
                    50 => r.oblique_angle = t.value.as_f64().unwrap_or(0.0).to_radians(),
                    70 => {
                        let fl = t.value.as_i32().unwrap_or(0) as u16;
                        r.flags = fl;
                        r.is_shape_file = (fl & 1) != 0;
                        r.is_vertical = (fl & 4) != 0;
                    }
                    71 => r.text_gen_flags = t.value.as_i32().unwrap_or(0) as u8,
                    1000 => {
                        // Autodesk stores TTF family name in XDATA in some files; handle gracefully if in body
                        r.ttf_family = Some(t.value.clone().into_string());
                    }
                    _ => {}
                }
            }
            if !r.name.is_empty() || r.is_shape_file {
                doc.text_styles.insert(r);
            }
        }
        "LTYPE" => {
            let mut r = Linetype {
                handle: h,
                owner_handle: owner,
                xdata,
                ..Default::default()
            };
            let mut current_dash: Option<LinetypeDash> = None;
            for t in body {
                match t.code {
                    2 => r.name = t.value.clone().into_string(),
                    3 => r.description = t.value.clone().into_string(),
                    40 => r.pattern_length = t.value.as_f64().unwrap_or(0.0),
                    70 => r.flags = t.value.as_i32().unwrap_or(0) as u16,
                    72 => {
                        if let Some(ch) = t.value.as_i32().and_then(|v| char::from_u32(v as u32)) {
                            r.alignment = ch;
                        }
                    }
                    49 => {
                        if let Some(d) = current_dash.take() {
                            r.dashes.push(d);
                        }
                        current_dash = Some(LinetypeDash {
                            length: t.value.as_f64().unwrap_or(0.0),
                            ..Default::default()
                        });
                    }
                    74 => {
                        if let Some(d) = &mut current_dash {
                            let cf = t.value.as_i32().unwrap_or(0) as i16;
                            d.complex_flags = cf;
                            d.is_absolute_rotation = (cf & 1) != 0;
                        }
                    }
                    75 => {
                        if let Some(d) = &mut current_dash {
                            d.shape_number = t.value.as_i32().unwrap_or(0) as i16;
                        }
                    }
                    340 => {
                        if let Some(d) = &mut current_dash {
                            if let Some(sh) = t.value.as_str().and_then(Handle::from_hex) {
                                d.style_handle = sh;
                            }
                        }
                    }
                    46 => {
                        if let Some(d) = &mut current_dash {
                            d.scale = t.value.as_f64().unwrap_or(1.0);
                        }
                    }
                    50 => {
                        if let Some(d) = &mut current_dash {
                            d.rotation = t.value.as_f64().unwrap_or(0.0).to_radians();
                        }
                    }
                    44 => {
                        if let Some(d) = &mut current_dash {
                            d.offset.x = t.value.as_f64().unwrap_or(0.0);
                        }
                    }
                    45 => {
                        if let Some(d) = &mut current_dash {
                            d.offset.y = t.value.as_f64().unwrap_or(0.0);
                        }
                    }
                    9 => {
                        if let Some(d) = &mut current_dash {
                            d.text = t.value.clone().into_string();
                        }
                    }
                    _ => {}
                }
            }
            if let Some(d) = current_dash {
                r.dashes.push(d);
            }
            if !r.name.is_empty() {
                doc.linetypes.insert(r);
            }
        }
        "VIEW" => {
            let mut r = View {
                handle: h,
                owner_handle: owner,
                xdata,
                ..Default::default()
            };
            for t in body {
                match t.code {
                    2 => r.name = t.value.clone().into_string(),
                    70 => {
                        let fl = t.value.as_i32().unwrap_or(0) as u16;
                        r.flags = fl;
                        r.is_pspace = (fl & 1) != 0;
                    }
                    40 => r.view_height = t.value.as_f64().unwrap_or(10.0),
                    41 => r.view_width = t.value.as_f64().unwrap_or(10.0),
                    10 => r.view_center.x = t.value.as_f64().unwrap_or(0.0),
                    20 => r.view_center.y = t.value.as_f64().unwrap_or(0.0),
                    11 => r.view_dir.x = t.value.as_f64().unwrap_or(0.0),
                    21 => r.view_dir.y = t.value.as_f64().unwrap_or(0.0),
                    31 => r.view_dir.z = t.value.as_f64().unwrap_or(1.0),
                    12 => r.target.x = t.value.as_f64().unwrap_or(0.0),
                    22 => r.target.y = t.value.as_f64().unwrap_or(0.0),
                    32 => r.target.z = t.value.as_f64().unwrap_or(0.0),
                    42 => r.lens_length = t.value.as_f64().unwrap_or(50.0),
                    43 => r.front_clip = t.value.as_f64().unwrap_or(0.0),
                    44 => r.back_clip = t.value.as_f64().unwrap_or(0.0),
                    50 => r.twist_angle = t.value.as_f64().unwrap_or(0.0).to_radians(),
                    71 => r.view_mode = t.value.as_i32().unwrap_or(0) as u16,
                    281 => r.render_mode = t.value.as_i32().unwrap_or(0) as u8,
                    72 => r.has_associated_ucs = t.value.as_bool().unwrap_or(false),
                    110 => r.ucs_origin.x = t.value.as_f64().unwrap_or(0.0),
                    120 => r.ucs_origin.y = t.value.as_f64().unwrap_or(0.0),
                    130 => r.ucs_origin.z = t.value.as_f64().unwrap_or(0.0),
                    111 => r.ucs_xdir.x = t.value.as_f64().unwrap_or(1.0),
                    121 => r.ucs_xdir.y = t.value.as_f64().unwrap_or(0.0),
                    131 => r.ucs_xdir.z = t.value.as_f64().unwrap_or(0.0),
                    112 => r.ucs_ydir.x = t.value.as_f64().unwrap_or(0.0),
                    122 => r.ucs_ydir.y = t.value.as_f64().unwrap_or(1.0),
                    132 => r.ucs_ydir.z = t.value.as_f64().unwrap_or(0.0),
                    79 => r.ucs_ortho_type = t.value.as_i32().unwrap_or(0) as i16,
                    146 => r.ucs_elevation = t.value.as_f64().unwrap_or(0.0),
                    73 => r.camera_plottable = t.value.as_bool().unwrap_or(false),
                    _ => {}
                }
            }
            if !r.name.is_empty() {
                doc.views.insert(r);
            }
        }
        "UCS" => {
            let mut r = Ucs {
                handle: h,
                owner_handle: owner,
                xdata,
                ..Default::default()
            };
            for t in body {
                match t.code {
                    2 => r.name = t.value.clone().into_string(),
                    70 => r.flags = t.value.as_i32().unwrap_or(0) as u16,
                    10 => r.origin.x = t.value.as_f64().unwrap_or(0.0),
                    20 => r.origin.y = t.value.as_f64().unwrap_or(0.0),
                    30 => r.origin.z = t.value.as_f64().unwrap_or(0.0),
                    11 => r.x_axis.x = t.value.as_f64().unwrap_or(1.0),
                    21 => r.x_axis.y = t.value.as_f64().unwrap_or(0.0),
                    31 => r.x_axis.z = t.value.as_f64().unwrap_or(0.0),
                    12 => r.y_axis.x = t.value.as_f64().unwrap_or(0.0),
                    22 => r.y_axis.y = t.value.as_f64().unwrap_or(1.0),
                    32 => r.y_axis.z = t.value.as_f64().unwrap_or(0.0),
                    146 => r.elevation = t.value.as_f64().unwrap_or(0.0),
                    71 => r.ortho_view_type = t.value.as_i32().unwrap_or(0) as i16,
                    13 => r.ortho_origin.x = t.value.as_f64().unwrap_or(0.0),
                    23 => r.ortho_origin.y = t.value.as_f64().unwrap_or(0.0),
                    33 => r.ortho_origin.z = t.value.as_f64().unwrap_or(0.0),
                    346 => {
                        if let Some(bh) = t.value.as_str().and_then(Handle::from_hex) {
                            r.base_ucs_handle = bh;
                        }
                    }
                    _ => {}
                }
            }
            if !r.name.is_empty() {
                doc.ucs_table.insert(r);
            }
        }
        "VPORT" => {
            let mut r = Vport {
                handle: h,
                owner_handle: owner,
                xdata,
                ..Default::default()
            };
            for t in body {
                match t.code {
                    2 => r.name = t.value.clone().into_string(),
                    70 => r.flags = t.value.as_i32().unwrap_or(0) as u16,
                    10 => r.lower_left.x = t.value.as_f64().unwrap_or(0.0),
                    20 => r.lower_left.y = t.value.as_f64().unwrap_or(0.0),
                    11 => r.upper_right.x = t.value.as_f64().unwrap_or(1.0),
                    21 => r.upper_right.y = t.value.as_f64().unwrap_or(1.0),
                    12 => r.view_center.x = t.value.as_f64().unwrap_or(0.0),
                    22 => r.view_center.y = t.value.as_f64().unwrap_or(0.0),
                    13 => r.snap_base.x = t.value.as_f64().unwrap_or(0.0),
                    23 => r.snap_base.y = t.value.as_f64().unwrap_or(0.0),
                    14 => r.snap_spacing.x = t.value.as_f64().unwrap_or(0.5),
                    24 => r.snap_spacing.y = t.value.as_f64().unwrap_or(0.5),
                    15 => r.grid_spacing.x = t.value.as_f64().unwrap_or(0.5),
                    25 => r.grid_spacing.y = t.value.as_f64().unwrap_or(0.5),
                    16 => r.view_dir.x = t.value.as_f64().unwrap_or(0.0),
                    26 => r.view_dir.y = t.value.as_f64().unwrap_or(0.0),
                    36 => r.view_dir.z = t.value.as_f64().unwrap_or(1.0),
                    17 => r.view_target.x = t.value.as_f64().unwrap_or(0.0),
                    27 => r.view_target.y = t.value.as_f64().unwrap_or(0.0),
                    37 => r.view_target.z = t.value.as_f64().unwrap_or(0.0),
                    40 => r.view_height = t.value.as_f64().unwrap_or(10.0),
                    41 => r.aspect_ratio = t.value.as_f64().unwrap_or(1.5),
                    42 => r.lens_length = t.value.as_f64().unwrap_or(50.0),
                    43 => r.front_clip = t.value.as_f64().unwrap_or(0.0),
                    44 => r.back_clip = t.value.as_f64().unwrap_or(0.0),
                    51 => r.twist_angle = t.value.as_f64().unwrap_or(0.0).to_radians(),
                    71 => r.view_mode = t.value.as_i32().unwrap_or(0) as u16,
                    72 => r.circle_zoom = t.value.as_i32().unwrap_or(1000) as i16,
                    75 => r.snap_on = t.value.as_bool().unwrap_or(false),
                    76 => r.grid_on = t.value.as_bool().unwrap_or(true),
                    77 => r.snap_style = t.value.as_bool().unwrap_or(false),
                    78 => r.snap_isopair = t.value.as_i32().unwrap_or(0) as i16,
                    281 => r.render_mode = t.value.as_i32().unwrap_or(0) as u8,
                    60 => r.grid_major = t.value.as_i32().unwrap_or(5) as i16,
                    61 => r.grid_flags = t.value.as_i32().unwrap_or(0) as u16,
                    110 => r.ucs_origin.x = t.value.as_f64().unwrap_or(0.0),
                    120 => r.ucs_origin.y = t.value.as_f64().unwrap_or(0.0),
                    130 => r.ucs_origin.z = t.value.as_f64().unwrap_or(0.0),
                    111 => r.ucs_xdir.x = t.value.as_f64().unwrap_or(1.0),
                    121 => r.ucs_xdir.y = t.value.as_f64().unwrap_or(0.0),
                    131 => r.ucs_xdir.z = t.value.as_f64().unwrap_or(0.0),
                    112 => r.ucs_ydir.x = t.value.as_f64().unwrap_or(0.0),
                    122 => r.ucs_ydir.y = t.value.as_f64().unwrap_or(1.0),
                    132 => r.ucs_ydir.z = t.value.as_f64().unwrap_or(0.0),
                    79 => r.ucs_ortho_type = t.value.as_i32().unwrap_or(0) as i16,
                    146 => r.ucs_elevation = t.value.as_f64().unwrap_or(0.0),
                    _ => {}
                }
            }
            if !r.name.is_empty() {
                doc.vports.insert(r);
            }
        }
        "APPID" => {
            let mut r = AppId {
                handle: h,
                owner_handle: owner,
                xdata,
                ..Default::default()
            };
            for t in body {
                match t.code {
                    2 => r.name = t.value.clone().into_string(),
                    70 => r.flags = t.value.as_i32().unwrap_or(0) as u16,
                    _ => {}
                }
            }
            if !r.name.is_empty() {
                doc.app_ids.insert(r);
            }
        }
        "DIMSTYLE" => {
            let mut r = DimStyle {
                handle: h,
                owner_handle: owner,
                xdata,
                vars: DimVars::default(),
                ..Default::default()
            };
            for t in body {
                match t.code {
                    2 => r.name = t.value.clone().into_string(),
                    70 => r.flags = t.value.as_i32().unwrap_or(0) as u16,
                    3 => r.vars.dimpost = t.value.clone().into_string(),
                    4 => r.vars.dimapost = t.value.clone().into_string(),
                    5 => r.vars.dimblk = t.value.clone().into_string(),
                    6 => r.vars.dimblk1 = t.value.clone().into_string(),
                    7 => r.vars.dimblk2 = t.value.clone().into_string(),
                    40 => r.vars.dimscale = t.value.as_f64().unwrap_or(1.0),
                    41 => r.vars.dimasz = t.value.as_f64().unwrap_or(0.18),
                    42 => r.vars.dimexo = t.value.as_f64().unwrap_or(0.0625),
                    43 => r.vars.dimdli = t.value.as_f64().unwrap_or(0.38),
                    44 => r.vars.dimexe = t.value.as_f64().unwrap_or(0.18),
                    45 => r.vars.dimrnd = t.value.as_f64().unwrap_or(0.0),
                    46 => r.vars.dimdle = t.value.as_f64().unwrap_or(0.0),
                    47 => r.vars.dimtp = t.value.as_f64().unwrap_or(0.0),
                    48 => r.vars.dimtm = t.value.as_f64().unwrap_or(0.0),
                    49 => r.vars.dimfxl = t.value.as_f64().unwrap_or(1.0),
                    50 => r.vars.dimjogang = t.value.as_f64().unwrap_or(45.0).to_radians(),
                    140 => r.vars.dimtxt = t.value.as_f64().unwrap_or(0.18),
                    141 => r.vars.dimcen = t.value.as_f64().unwrap_or(0.09),
                    142 => r.vars.dimtsz = t.value.as_f64().unwrap_or(0.0),
                    143 => r.vars.dimaltf = t.value.as_f64().unwrap_or(25.4),
                    144 => r.vars.dimlfac = t.value.as_f64().unwrap_or(1.0),
                    145 => r.vars.dimtvp = t.value.as_f64().unwrap_or(0.0),
                    146 => r.vars.dimtfac = t.value.as_f64().unwrap_or(1.0),
                    147 => r.vars.dimgap = t.value.as_f64().unwrap_or(0.09),
                    71 => r.vars.dimtol = t.value.as_bool().unwrap_or(false),
                    72 => r.vars.dimlim = t.value.as_bool().unwrap_or(false),
                    73 => r.vars.dimtih = t.value.as_bool().unwrap_or(true),
                    74 => r.vars.dimtoh = t.value.as_bool().unwrap_or(true),
                    75 => r.vars.dimse1 = t.value.as_bool().unwrap_or(false),
                    76 => r.vars.dimse2 = t.value.as_bool().unwrap_or(false),
                    77 => r.vars.dimtad = t.value.as_i32().unwrap_or(0) as i16,
                    78 => r.vars.dimzin = t.value.as_i32().unwrap_or(0) as i16,
                    79 => r.vars.dimazin = t.value.as_i32().unwrap_or(0) as i16,
                    170 => r.vars.dimalt = t.value.as_bool().unwrap_or(false),
                    171 => r.vars.dimaltd = t.value.as_i32().unwrap_or(2) as i16,
                    172 => r.vars.dimtofl = t.value.as_bool().unwrap_or(false),
                    173 => r.vars.dimsah = t.value.as_bool().unwrap_or(false),
                    174 => r.vars.dimtix = t.value.as_bool().unwrap_or(false),
                    175 => r.vars.dimsoxd = t.value.as_bool().unwrap_or(false),
                    176 => r.vars.dimclrd = Color::from_dxf_aci(t.value.as_i32().unwrap_or(0) as i16),
                    177 => r.vars.dimclre = Color::from_dxf_aci(t.value.as_i32().unwrap_or(0) as i16),
                    178 => r.vars.dimclrt = Color::from_dxf_aci(t.value.as_i32().unwrap_or(0) as i16),
                    179 => r.vars.dimadec = t.value.as_i32().unwrap_or(0) as i16,
                    271 => r.vars.dimdec = t.value.as_i32().unwrap_or(4) as i16,
                    272 => r.vars.dimtdec = t.value.as_i32().unwrap_or(4) as i16,
                    273 => r.vars.dimaltu = t.value.as_i32().unwrap_or(2) as i16,
                    274 => r.vars.dimalttd = t.value.as_i32().unwrap_or(2) as i16,
                    275 => r.vars.dimaunit = t.value.as_i32().unwrap_or(0) as i16,
                    276 => r.vars.dimfrac = t.value.as_i32().unwrap_or(0) as i16,
                    277 => r.vars.dimlunit = t.value.as_i32().unwrap_or(2) as i16,
                    278 => {
                        if let Some(ch) = t.value.as_i32().and_then(|v| char::from_u32(v as u32)) {
                            r.vars.dimdsep = ch;
                        }
                    }
                    279 => r.vars.dimtmove = t.value.as_i32().unwrap_or(0) as i16,
                    280 => r.vars.dimjust = t.value.as_i32().unwrap_or(0) as i16,
                    281 => r.vars.dimsd1 = t.value.as_bool().unwrap_or(false),
                    282 => r.vars.dimsd2 = t.value.as_bool().unwrap_or(false),
                    283 => r.vars.dimtolj = t.value.as_i32().unwrap_or(1) as i16,
                    284 => r.vars.dimtzin = t.value.as_i32().unwrap_or(0) as i16,
                    285 => r.vars.dimaltz = t.value.as_i32().unwrap_or(0) as i16,
                    286 => r.vars.dimalttz = t.value.as_i32().unwrap_or(0) as i16,
                    288 => r.vars.dimupt = t.value.as_bool().unwrap_or(false),
                    289 => r.vars.dimatfit = t.value.as_i32().unwrap_or(3) as i16,
                    290 => r.vars.dimfxlon = t.value.as_bool().unwrap_or(false),
                    340 => {
                        if let Some(sh) = t.value.as_str().and_then(Handle::from_hex) {
                            r.vars.dimtxsty_handle = sh;
                        }
                    }
                    341 => {
                        if let Some(lh) = t.value.as_str().and_then(Handle::from_hex) {
                            r.vars.dimldrblk_handle = lh;
                        }
                    }
                    371 => r.vars.dimlwd = LineWeight::from_dxf_i16(t.value.as_i32().unwrap_or(-2) as i16),
                    372 => r.vars.dimlwe = LineWeight::from_dxf_i16(t.value.as_i32().unwrap_or(-2) as i16),
                    69 => r.vars.dimtfill = t.value.as_i32().unwrap_or(0) as i16,
                    _ => {}
                }
            }
            if !r.name.is_empty() {
                doc.dim_styles.insert(r);
            }
        }
        _ => {}
    }
}

fn split_xdata(tokens: &[DxfToken]) -> (&[DxfToken], crust_core::xdata::ExtendedData) {
    if let Some(pos) = tokens.iter().position(|t| t.code == 1001) {
        (&tokens[..pos], parse_xdata(&tokens[pos..]))
    } else {
        (tokens, Default::default())
    }
}

/// Writes `SECTION / TABLES` across all symbol tables for `doc.version()`.
pub fn write_tables(em: &mut DxfEmitter, doc: &Document) {
    let ver = doc.version();
    let r13 = ver.requires_dxf_r13_structure();

    em.str(0, "SECTION");
    em.str(2, "TABLES");

    let emit_table_hdr = |em: &mut DxfEmitter, name: &str, h: Handle, count: usize| {
        em.str(0, "TABLE");
        em.str(2, name);
        if r13 {
            em.handle(5, h);
            if ver >= CadVersion::R2000 {
                em.handle(330, Handle::NULL);
            }
            em.str(100, "AcDbSymbolTable");
        }
        em.i16(70, count as i16);
    };

    // 1. VPORT
    emit_table_hdr(em, "VPORT", doc.vports.handle, doc.vports.len());
    for vp in doc.vports.iter() {
        em.str(0, "VPORT");
        if r13 {
            em.handle(5, vp.handle);
            if ver >= CadVersion::R2000 {
                em.handle(330, doc.vports.handle);
            }
            em.str(100, "AcDbSymbolTableRecord");
            em.str(100, "AcDbViewportTableRecord");
        }
        em.str(2, &vp.name);
        em.i16(70, vp.flags as i16);
        em.pt2(10, vp.lower_left);
        em.pt2(11, vp.upper_right);
        em.pt2(12, vp.view_center);
        em.pt2(13, vp.snap_base);
        em.pt2(14, vp.snap_spacing);
        em.pt2(15, vp.grid_spacing);
        em.pt3(16, vp.view_dir.to_point3());
        em.pt3(17, vp.view_target);
        em.f64(40, vp.view_height);
        em.f64(41, vp.aspect_ratio);
        em.f64(42, vp.lens_length);
        em.f64(43, vp.front_clip);
        em.f64(44, vp.back_clip);
        em.f64(50, 0.0);
        em.f64(51, vp.twist_angle.to_degrees());
        em.i16(71, vp.view_mode as i16);
        em.i16(72, vp.circle_zoom);
        em.i16(75, i16::from(vp.snap_on));
        em.i16(76, i16::from(vp.grid_on));
        em.i16(77, i16::from(vp.snap_style));
        em.i16(78, vp.snap_isopair);
        if ver >= CadVersion::R2000 {
            em.i16(281, i16::from(vp.render_mode));
            em.pt3(110, vp.ucs_origin);
            em.pt3(111, vp.ucs_xdir.to_point3());
            em.pt3(112, vp.ucs_ydir.to_point3());
            em.i16(79, vp.ucs_ortho_type);
            em.f64(146, vp.ucs_elevation);
        }
        write_xdata(em, &vp.xdata);
    }
    em.str(0, "ENDTAB");

    // 2. LTYPE
    emit_table_hdr(em, "LTYPE", doc.linetypes.handle, doc.linetypes.len());
    for lt in doc.linetypes.iter() {
        em.str(0, "LTYPE");
        if r13 {
            em.handle(5, lt.handle);
            if ver >= CadVersion::R2000 {
                em.handle(330, doc.linetypes.handle);
            }
            em.str(100, "AcDbSymbolTableRecord");
            em.str(100, "AcDbLinetypeTableRecord");
        }
        em.str(2, &lt.name);
        em.i16(70, lt.flags as i16);
        em.str(3, &lt.description);
        em.i16(72, lt.alignment as i16);
        em.i16(73, lt.dashes.len() as i16);
        em.f64(40, lt.pattern_length);
        for d in &lt.dashes {
            em.f64(49, d.length);
            if r13 {
                em.i16(74, d.complex_flags);
                if (d.complex_flags & 6) != 0 {
                    em.i16(75, d.shape_number);
                    em.handle(340, d.style_handle);
                    em.f64(46, d.scale);
                    em.f64(50, d.rotation.to_degrees());
                    em.f64(44, d.offset.x);
                    em.f64(45, d.offset.y);
                    if !d.text.is_empty() {
                        em.str(9, &d.text);
                    }
                }
            }
        }
        write_xdata(em, &lt.xdata);
    }
    em.str(0, "ENDTAB");

    // 3. LAYER
    emit_table_hdr(em, "LAYER", doc.layers.handle, doc.layers.len());
    for lay in doc.layers.iter() {
        em.str(0, "LAYER");
        if r13 {
            em.handle(5, lay.handle);
            if ver >= CadVersion::R2000 {
                em.handle(330, doc.layers.handle);
            }
            em.str(100, "AcDbSymbolTableRecord");
            em.str(100, "AcDbLayerTableRecord");
        }
        em.str(2, &lay.name);
        let mut fl = lay.flags;
        if lay.is_frozen { fl |= 1; } else { fl &= !1; }
        if lay.is_frozen_in_new_vp { fl |= 2; } else { fl &= !2; }
        if lay.is_locked { fl |= 4; } else { fl &= !4; }
        em.i16(70, fl as i16);
        let aci = lay.color.to_dxf_aci().clamp(1, 255);
        em.i16(62, if lay.is_on { aci } else { -aci });
        if ver.is_r2004_or_later() {
            if let Some(tc) = lay.color.to_dxf_truecolor() {
                em.i32(420, tc);
            }
        }
        em.str(6, &lay.linetype_name);
        if ver >= CadVersion::R2000 {
            em.bool(290, lay.plottable);
            em.i16(370, lay.lineweight.to_dxf_i16());
            let ps_h = if lay.plotstyle_handle.is_null() {
                doc.header.cepsnid_handle
            } else {
                lay.plotstyle_handle
            };
            if !ps_h.is_null() {
                em.handle(390, ps_h);
            }
        }
        write_xdata(em, &lay.xdata);
    }
    em.str(0, "ENDTAB");

    // 4. STYLE
    emit_table_hdr(em, "STYLE", doc.text_styles.handle, doc.text_styles.len());
    for sty in doc.text_styles.iter() {
        em.str(0, "STYLE");
        if r13 {
            em.handle(5, sty.handle);
            if ver >= CadVersion::R2000 {
                em.handle(330, doc.text_styles.handle);
            }
            em.str(100, "AcDbSymbolTableRecord");
            em.str(100, "AcDbTextStyleTableRecord");
        }
        em.str(2, &sty.name);
        let mut fl = sty.flags;
        if sty.is_shape_file { fl |= 1; } else { fl &= !1; }
        if sty.is_vertical { fl |= 4; } else { fl &= !4; }
        em.i16(70, fl as i16);
        em.f64(40, sty.fixed_height);
        em.f64(41, sty.width_factor);
        em.f64(50, sty.oblique_angle.to_degrees());
        em.i16(71, i16::from(sty.text_gen_flags));
        em.f64(42, sty.last_height);
        em.str(3, &sty.font_file);
        em.str(4, &sty.bigfont_file);
        write_xdata(em, &sty.xdata);
    }
    em.str(0, "ENDTAB");

    // 5. VIEW
    emit_table_hdr(em, "VIEW", doc.views.handle, doc.views.len());
    for vw in doc.views.iter() {
        em.str(0, "VIEW");
        if r13 {
            em.handle(5, vw.handle);
            if ver >= CadVersion::R2000 {
                em.handle(330, doc.views.handle);
            }
            em.str(100, "AcDbSymbolTableRecord");
            em.str(100, "AcDbViewTableRecord");
        }
        em.str(2, &vw.name);
        em.i16(70, vw.flags as i16);
        em.f64(40, vw.view_height);
        em.pt2(10, vw.view_center);
        em.f64(41, vw.view_width);
        em.pt3(11, vw.view_dir.to_point3());
        em.pt3(12, vw.target);
        em.f64(42, vw.lens_length);
        em.f64(43, vw.front_clip);
        em.f64(44, vw.back_clip);
        em.f64(50, vw.twist_angle.to_degrees());
        em.i16(71, vw.view_mode as i16);
        if ver >= CadVersion::R2000 {
            em.i16(281, i16::from(vw.render_mode));
            em.bool(72, vw.has_associated_ucs);
            if vw.has_associated_ucs {
                em.pt3(110, vw.ucs_origin);
                em.pt3(111, vw.ucs_xdir.to_point3());
                em.pt3(112, vw.ucs_ydir.to_point3());
                em.i16(79, vw.ucs_ortho_type);
                em.f64(146, vw.ucs_elevation);
            }
        }
        write_xdata(em, &vw.xdata);
    }
    em.str(0, "ENDTAB");

    // 6. UCS
    emit_table_hdr(em, "UCS", doc.ucs_table.handle, doc.ucs_table.len());
    for ucs in doc.ucs_table.iter() {
        em.str(0, "UCS");
        if r13 {
            em.handle(5, ucs.handle);
            if ver >= CadVersion::R2000 {
                em.handle(330, doc.ucs_table.handle);
            }
            em.str(100, "AcDbSymbolTableRecord");
            em.str(100, "AcDbUCSTableRecord");
        }
        em.str(2, &ucs.name);
        em.i16(70, ucs.flags as i16);
        em.pt3(10, ucs.origin);
        em.pt3(11, ucs.x_axis.to_point3());
        em.pt3(12, ucs.y_axis.to_point3());
        if ver >= CadVersion::R2000 {
            em.i16(79, ucs.ortho_view_type);
            em.f64(146, ucs.elevation);
            em.i16(71, ucs.ortho_view_type);
            em.pt3(13, ucs.ortho_origin);
        }
        write_xdata(em, &ucs.xdata);
    }
    em.str(0, "ENDTAB");

    // 7. APPID
    emit_table_hdr(em, "APPID", doc.app_ids.handle, doc.app_ids.len());
    for app in doc.app_ids.iter() {
        em.str(0, "APPID");
        if r13 {
            em.handle(5, app.handle);
            if ver >= CadVersion::R2000 {
                em.handle(330, doc.app_ids.handle);
            }
            em.str(100, "AcDbSymbolTableRecord");
            em.str(100, "AcDbRegAppTableRecord");
        }
        em.str(2, &app.name);
        em.i16(70, app.flags as i16);
        write_xdata(em, &app.xdata);
    }
    em.str(0, "ENDTAB");

    // 8. DIMSTYLE
    em.str(0, "TABLE");
    em.str(2, "DIMSTYLE");
    if r13 {
        em.handle(5, doc.dim_styles.handle);
        if ver >= CadVersion::R2000 {
            em.handle(330, Handle::NULL);
        }
        em.str(100, "AcDbSymbolTable");
    }
    em.i16(70, doc.dim_styles.len() as i16);
    if r13 {
        em.str(100, "AcDbDimStyleTable");
        em.i16(71, doc.dim_styles.len() as i16);
    }
    for ds in doc.dim_styles.iter() {
        em.str(0, "DIMSTYLE");
        if r13 {
            // Note: DIMSTYLE records use group 105 for handle in DXF!
            em.handle(105, ds.handle);
            if ver >= CadVersion::R2000 {
                em.handle(330, doc.dim_styles.handle);
            }
            em.str(100, "AcDbSymbolTableRecord");
            em.str(100, "AcDbDimStyleTableRecord");
        }
        em.str(2, &ds.name);
        em.i16(70, ds.flags as i16);
        let v = &ds.vars;
        if !v.dimpost.is_empty() { em.str(3, &v.dimpost); }
        if !v.dimapost.is_empty() { em.str(4, &v.dimapost); }
        if !r13 {
            if !v.dimblk.is_empty() { em.str(5, &v.dimblk); }
            if !v.dimblk1.is_empty() { em.str(6, &v.dimblk1); }
            if !v.dimblk2.is_empty() { em.str(7, &v.dimblk2); }
        }
        em.f64(40, v.dimscale);
        em.f64(41, v.dimasz);
        em.f64(42, v.dimexo);
        em.f64(43, v.dimdli);
        em.f64(44, v.dimexe);
        em.f64(45, v.dimrnd);
        em.f64(46, v.dimdle);
        em.f64(47, v.dimtp);
        em.f64(48, v.dimtm);
        em.f64(140, v.dimtxt);
        em.f64(141, v.dimcen);
        em.f64(142, v.dimtsz);
        em.f64(143, v.dimaltf);
        em.f64(144, v.dimlfac);
        em.f64(145, v.dimtvp);
        em.f64(146, v.dimtfac);
        em.f64(147, v.dimgap);
        em.i16(71, i16::from(v.dimtol));
        em.i16(72, i16::from(v.dimlim));
        em.i16(73, i16::from(v.dimtih));
        em.i16(74, i16::from(v.dimtoh));
        em.i16(75, i16::from(v.dimse1));
        em.i16(76, i16::from(v.dimse2));
        em.i16(77, v.dimtad);
        em.i16(78, v.dimzin);
        em.i16(170, i16::from(v.dimalt));
        em.i16(171, v.dimaltd);
        em.i16(172, i16::from(v.dimtofl));
        em.i16(173, i16::from(v.dimsah));
        em.i16(174, i16::from(v.dimtix));
        em.i16(175, i16::from(v.dimsoxd));
        em.i16(176, v.dimclrd.to_dxf_aci());
        em.i16(177, v.dimclre.to_dxf_aci());
        em.i16(178, v.dimclrt.to_dxf_aci());
        if r13 {
            em.i16(271, v.dimdec);
            em.i16(272, v.dimtdec);
            em.i16(273, v.dimaltu);
            em.i16(274, v.dimalttd);
            em.i16(275, v.dimaunit);
            em.i16(280, v.dimjust);
            em.i16(281, i16::from(v.dimsd1));
            em.i16(282, i16::from(v.dimsd2));
            em.i16(283, v.dimtolj);
            em.i16(284, v.dimtzin);
            em.i16(285, v.dimaltz);
            em.i16(286, v.dimalttz);
            em.i16(288, i16::from(v.dimupt));
            if !v.dimtxsty_handle.is_null() {
                em.handle(340, v.dimtxsty_handle);
            }
        }
        if ver >= CadVersion::R2000 {
            em.i16(79, v.dimazin);
            em.i16(179, v.dimadec);
            em.i16(276, v.dimfrac);
            em.i16(277, v.dimlunit);
            em.i16(278, v.dimdsep as i16);
            em.i16(279, v.dimtmove);
            em.i16(289, v.dimatfit);
            if !v.dimldrblk_handle.is_null() {
                em.handle(341, v.dimldrblk_handle);
            }
            em.i16(371, v.dimlwd.to_dxf_i16());
            em.i16(372, v.dimlwe.to_dxf_i16());
        }
        if ver >= CadVersion::R2007 {
            em.f64(49, v.dimfxl);
            em.f64(50, v.dimjogang.to_degrees());
            em.bool(290, v.dimfxlon);
            em.i16(69, v.dimtfill);
            em.i16(70, v.dimtfillclr.to_dxf_aci());
        }
        write_xdata(em, &ds.xdata);
    }
    em.str(0, "ENDTAB");

    // 9. BLOCK_RECORD (R13+)
    if r13 {
        emit_table_hdr(em, "BLOCK_RECORD", doc.blocks.handle, doc.blocks.len());
        for blk in doc.blocks.iter() {
            em.str(0, "BLOCK_RECORD");
            em.handle(5, blk.handle);
            if ver >= CadVersion::R2000 {
                em.handle(330, doc.blocks.handle);
            }
            em.str(100, "AcDbSymbolTableRecord");
            em.str(100, "AcDbBlockTableRecord");
            em.str(2, &blk.name);
            if !blk.layout_handle.is_null() {
                em.handle(340, blk.layout_handle);
            }
            if ver >= CadVersion::R2007 {
                em.i16(70, blk.insert_units);
                em.bool(280, blk.explodable);
                em.i16(281, i16::from(blk.scalability));
            }
            if !blk.preview_icon.is_empty() {
                em.binary_chunk(310, &blk.preview_icon);
            }
            write_xdata(em, &blk.xdata);
        }
        em.str(0, "ENDTAB");
    }

    em.str(0, "ENDSEC");
}
