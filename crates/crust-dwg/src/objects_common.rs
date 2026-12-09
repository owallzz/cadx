//! DWG object header/footer framing, EED (`XDATA`), ProxyGraphics, and `AcDbEntity` common metadata.

use crate::bitstream::{assemble_object_streams, BitReader, BitWriter};
use crate::crc::crc16_dwg;
use crust_core::codepage::CodePage;
use crust_core::entities::EntityCommon;
use crust_core::error::{CadError, Diagnostic, ReadMode, Result};
use crust_core::handle::Handle;
use crust_core::math::Point3;
use crust_core::style::{LineWeight, PlotStyleMode};
use crust_core::version::CadVersion;
use crust_core::xdata::{ExtendedData, ProxyGraphics, XDataItem};
use crust_core::Document;
use std::collections::HashMap;

/// Decoded single DWG object streams ready for type-specific parsing.
pub struct ParsedObjectFrame<'a> {
    pub obj_type: u16,
    pub handle: Handle,
    pub eed: ExtendedData,
    pub proxy_graphics: Option<ProxyGraphics>,
    pub raw_payload: &'a [u8],
    pub main: BitReader<'a>,
    pub strings: Option<BitReader<'a>>,
    pub handles: BitReader<'a>,
    pub obj_size_bits: usize,
}

/// Peeks only the DWG object type (`ot`) for the record at `data[offset..]` without
/// decoding EED or object bodies.
pub fn peek_object_type(
    data: &[u8],
    offset: usize,
    version: CadVersion,
    codepage: CodePage,
) -> Result<u16> {
    if offset >= data.len() {
        return Err(CadError::CorruptData(format!(
            "DWG object offset {offset:#x} exceeds section length {}",
            data.len()
        )));
    }
    let mut size_r = BitReader::new(&data[offset..], version, codepage);
    let obj_byte_size = size_r.read_ms()? as usize;
    if version.is_r2010_or_later() {
        let _ = size_r.read_umc()?;
    }
    let body_start = offset + (size_r.bit_pos() / 8);
    if body_start + obj_byte_size + 2 > data.len() || obj_byte_size == 0 {
        return Err(CadError::CorruptData(format!(
            "DWG object at {offset:#x} (len {obj_byte_size}) exceeds section bounds"
        )));
    }
    let mut main = BitReader::new(&data[body_start..body_start + obj_byte_size], version, codepage);
    main.read_ot(version)
}

/// Decodes an object record at `data[offset..]`: verifies `CRC-16`, reads object type, handle, EED,
/// and locates `main`, `strings` (`R2007+`), and `handles` bitstreams.
#[allow(clippy::too_many_arguments)]
pub fn parse_object_frame<'a>(
    data: &'a [u8],
    offset: usize,
    version: CadVersion,
    codepage: CodePage,
    doc: &Document,
    is_entity_fn: &dyn Fn(u16) -> bool,
    mode: ReadMode,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<ParsedObjectFrame<'a>> {
    let mut size_r = BitReader::new(&data[offset..], version, codepage);
    let ms_start_pos = size_r.bit_pos();
    let obj_byte_size = size_r.read_ms()? as usize;
    let body_rel = (size_r.bit_pos() - ms_start_pos) / 8;

    let mut r2010_hbits = 0usize;
    let body_start = if version.is_r2010_or_later() {
        let umc = size_r.read_umc()? as usize;
        r2010_hbits = umc;
        offset + (size_r.bit_pos() / 8)
    } else {
        let _ = body_rel;
        offset + (size_r.bit_pos() / 8)
    };
    let header_bytes_len = body_start - offset;

    let total_payload_end = body_start + obj_byte_size;
    if total_payload_end + 2 > data.len() {
        return Err(CadError::CorruptData(format!(
            "DWG object at {offset:#x} (len {obj_byte_size}) exceeds section bounds"
        )));
    }

    // Verify per-object CRC-16 over [MS + optional UMC + body]
    let stored_crc = u16::from_le_bytes([data[total_payload_end], data[total_payload_end + 1]]);
    let calc_crc = crc16_dwg(0xC0C1, &data[offset..total_payload_end]);
    if stored_crc != calc_crc {
        if mode == ReadMode::Strict {
            return Err(CadError::CrcMismatch {
                context: format!("DWG object at {offset:#x}"),
                expected: u64::from(stored_crc),
                actual: u64::from(calc_crc),
            });
        }
        diagnostics.push(Diagnostic::warning(
            "DWG_OBJECT_CRC",
            format!("DWG object CRC mismatch at {offset:#x}: {stored_crc:#x} != {calc_crc:#x}"),
        ));
    }
    let _ = header_bytes_len;

    let raw_payload = &data[body_start..total_payload_end];
    let mut main = BitReader::new(raw_payload, version, codepage);
    let obj_type = main.read_ot(version)?;

    let mut obj_size_bits = if version.is_r2010_or_later() {
        let total_bits = raw_payload.len() * 8;
        if r2010_hbits > total_bits {
            return Err(CadError::CorruptData(
                "R2010+ handle stream size exceeds object bits".to_string(),
            ));
        }
        total_bits - r2010_hbits
    } else if version >= CadVersion::R2000 {
        main.read_rl()? as usize
    } else {
        raw_payload.len() * 8
    };

    let (_, handle) = main.read_handle(Handle::NULL)?;
    let eed = read_eed(&mut main, doc, codepage)?;

    let mut proxy_graphics = None;
    let is_ent = is_entity_fn(obj_type);
    if is_ent {
        let has_graphic = main.read_bit()?;
        if has_graphic {
            let gsize = if version >= CadVersion::R2010 {
                main.read_bll()? as usize
            } else {
                main.read_rl()? as usize
            };
            if gsize <= main.remaining_bits() / 8 {
                let raw_bytes = main.read_bytes(gsize)?;
                proxy_graphics = Some(ProxyGraphics {
                    raw_bytes,
                    chunks: Vec::new(),
                });
            }
        }
    }

    if matches!(version, CadVersion::R13 | CadVersion::R14) {
        obj_size_bits = main.read_rl()? as usize;
    }

    // Open R2007+ string stream relative to `obj_size_bits`
    let mut strings = None;
    if version.uses_string_stream_dwg() && obj_size_bits > 0 && obj_size_bits <= raw_payload.len() * 8
    {
        let mut sr = BitReader::new(raw_payload, version, codepage);
        sr.set_bit_pos(obj_size_bits - 1)?;
        if sr.read_bit()? && obj_size_bits >= 17 {
            sr.set_bit_pos(obj_size_bits - 17)?;
            let lo = sr.read_rs()?;
            let (sz_pos, str_bits) = if (lo & 0x8000) != 0 && obj_size_bits >= 33 {
                sr.set_bit_pos(obj_size_bits - 33)?;
                let hi = sr.read_rs()?;
                (
                    obj_size_bits - 33,
                    usize::from(lo & 0x7FFF) | (usize::from(hi) << 15),
                )
            } else {
                (obj_size_bits - 17, usize::from(lo))
            };
            if str_bits <= sz_pos {
                let mut str_r = BitReader::with_bit_limit(raw_payload, sz_pos, version, codepage);
                str_r.set_bit_pos(sz_pos - str_bits)?;
                strings = Some(str_r);
            }
        }
    }

    let mut handles = BitReader::new(raw_payload, version, codepage);
    if obj_size_bits <= raw_payload.len() * 8 {
        handles.set_bit_pos(obj_size_bits)?;
    }

    Ok(ParsedObjectFrame {
        obj_type,
        handle,
        eed,
        proxy_graphics,
        raw_payload,
        main,
        strings,
        handles,
        obj_size_bits,
    })
}

fn read_eed(r: &mut BitReader<'_>, doc: &Document, codepage: CodePage) -> Result<ExtendedData> {
    let mut xdata = ExtendedData::default();
    loop {
        let size = r.read_bs_u16()? as usize;
        if size == 0 {
            break;
        }
        let (_, app_h) = r.read_handle(Handle::NULL)?;
        let app_name = doc
            .app_ids
            .get(app_h)
            .map(|a| a.name.clone())
            .unwrap_or_else(|| format!("APP_{}", app_h.to_hex()));
        let mut items = Vec::new();
        let bytes = r.read_bytes(size)?;
        let mut er = BitReader::new(&bytes, r.version, codepage);
        while er.remaining_bits() >= 8 {
            let code = er.read_rc()?;
            match code {
                0 => {
                    let s = if r.version >= CadVersion::R2007 {
                        let c_len = er.read_rs()? as usize;
                        let mut units = Vec::with_capacity(c_len.min(er.remaining_bits() / 16));
                        for _ in 0..c_len {
                            if er.remaining_bits() < 16 {
                                break;
                            }
                            units.push(er.read_rs()?);
                        }
                        String::from_utf16_lossy(&units)
                    } else {
                        let b_len = usize::from(er.read_rc()?);
                        let _cp = er.read_rs()?;
                        let raw = er.read_bytes(b_len.min(er.remaining_bits() / 8))?;
                        codepage.decode_bytes(&raw)
                    };
                    items.push(XDataItem::String(s));
                }
                1 => {} // unused invalid
                2 => {
                    let ch = er.read_rc()?;
                    items.push(XDataItem::ControlBrace { open: ch == 0 });
                }
                3 => {
                    if er.remaining_bits() >= 64 {
                        let h = er.read_rll()?;
                        items.push(XDataItem::LayerName(format!("LAYER_{:X}", h)));
                    }
                }
                4 => {
                    let len = usize::from(er.read_rc()?);
                    let raw = er.read_bytes(len.min(er.remaining_bits() / 8))?;
                    items.push(XDataItem::BinaryChunk(raw));
                }
                5 => {
                    if er.remaining_bits() >= 64 {
                        let raw = er.read_bytes(8)?;
                        let h = u64::from_be_bytes(raw.try_into().unwrap());
                        items.push(XDataItem::Handle(Handle(h)));
                    }
                }
                10..=13 => {
                    if er.remaining_bits() >= 192 {
                        let pt = er.read_3rd()?;
                        let item = match code {
                            10 => XDataItem::Point3D(pt),
                            11 => XDataItem::WorldSpacePosition(pt),
                            12 => XDataItem::WorldSpaceDisplacement(pt),
                            _ => XDataItem::WorldDirection(pt),
                        };
                        items.push(item);
                    }
                }
                40..=42 => {
                    if er.remaining_bits() >= 64 {
                        let v = er.read_rd()?;
                        let item = match code {
                            40 => XDataItem::Real(v),
                            41 => XDataItem::Distance(v),
                            _ => XDataItem::ScaleFactor(v),
                        };
                        items.push(item);
                    }
                }
                70 => {
                    if er.remaining_bits() >= 16 {
                        items.push(XDataItem::Int16(er.read_rs()? as i16));
                    }
                }
                71 => {
                    if er.remaining_bits() >= 32 {
                        items.push(XDataItem::Int32(er.read_rl()? as i32));
                    }
                }
                _ => break,
            }
        }
        xdata.apps.insert(app_name, items);
    }
    Ok(xdata)
}

fn write_eed(
    w: &mut BitWriter,
    xdata: &ExtendedData,
    app_lookup: &HashMap<String, Handle>,
    version: CadVersion,
    codepage: CodePage,
) {
    for (app_name, items) in &xdata.apps {
        let Some(&app_h) = app_lookup.get(&app_name.to_ascii_uppercase()) else {
            continue;
        };
        let mut ew = BitWriter::new(version, codepage);
        for item in items {
            match item {
                XDataItem::String(s) => {
                    ew.write_rc(0);
                    if version >= CadVersion::R2007 {
                        let units: Vec<u16> = s.encode_utf16().collect();
                        ew.write_rs(units.len() as u16);
                        for u in units {
                            ew.write_rs(u);
                        }
                    } else {
                        let b = codepage.encode_str(s, true);
                        let len = b.len().min(255);
                        ew.write_rc(len as u8);
                        ew.write_rs(codepage as u16);
                        ew.write_bytes(&b[..len]);
                    }
                }
                XDataItem::ControlBrace { open } => {
                    ew.write_rc(2);
                    ew.write_rc(if *open { 0 } else { 1 });
                }
                XDataItem::LayerName(l) => {
                    ew.write_rc(3);
                    let _ = l;
                    ew.write_rll(0);
                }
                XDataItem::BinaryChunk(b) => {
                    ew.write_rc(4);
                    let len = b.len().min(127);
                    ew.write_rc(len as u8);
                    ew.write_bytes(&b[..len]);
                }
                XDataItem::Handle(h) => {
                    ew.write_rc(5);
                    ew.write_bytes(&h.0.to_be_bytes());
                }
                XDataItem::Point3D(p) => { ew.write_rc(10); ew.write_3rd(*p); }
                XDataItem::WorldSpacePosition(p) => { ew.write_rc(11); ew.write_3rd(*p); }
                XDataItem::WorldSpaceDisplacement(p) => { ew.write_rc(12); ew.write_3rd(*p); }
                XDataItem::WorldDirection(p) => { ew.write_rc(13); ew.write_3rd(*p); }
                XDataItem::Real(v) => { ew.write_rc(40); ew.write_rd(*v); }
                XDataItem::Distance(v) => { ew.write_rc(41); ew.write_rd(*v); }
                XDataItem::ScaleFactor(v) => { ew.write_rc(42); ew.write_rd(*v); }
                XDataItem::Int16(v) => { ew.write_rc(70); ew.write_rs(*v as u16); }
                XDataItem::Int32(v) => { ew.write_rc(71); ew.write_rl(*v as u32); }
            }
        }
        let bytes = ew.into_bytes();
        w.write_bs_u16(bytes.len() as u16);
        w.write_handle(5, app_h);
        w.write_bytes(&bytes);
    }
    w.write_bs(0);
}

/// Assembles a complete DWG object binary record `[MS (+ UMC)] + body + CRC-16`.
#[allow(clippy::too_many_arguments)]
pub fn build_object_record(
    version: CadVersion,
    codepage: CodePage,
    obj_type: u16,
    obj_handle: Handle,
    xdata: &ExtendedData,
    proxy_graphics: Option<&ProxyGraphics>,
    is_entity: bool,
    app_lookup: &HashMap<String, Handle>,
    body_main: &BitWriter,
    strings: Option<&BitWriter>,
    handles: &BitWriter,
) -> Vec<u8> {
    let mut pre = BitWriter::new(version, codepage);
    pre.write_ot(obj_type, version);

    // Reserve placeholder if R2000–R2007 `RL obj_size_bits` appears before handle
    let mut post_handle = BitWriter::new(version, codepage);
    post_handle.write_handle(0, obj_handle);
    write_eed(&mut post_handle, xdata, app_lookup, version, codepage);
    if is_entity {
        if let Some(pg) = proxy_graphics {
            if !pg.raw_bytes.is_empty() {
                post_handle.write_bit(true);
                if version >= CadVersion::R2010 {
                    post_handle.write_bll(pg.raw_bytes.len() as u64);
                } else {
                    post_handle.write_rl(pg.raw_bytes.len() as u32);
                }
                post_handle.write_bytes(&pg.raw_bytes);
            } else {
                post_handle.write_bit(false);
            }
        } else {
            post_handle.write_bit(false);
        }
    }

    let (full_main, handle_start_bits) = if matches!(version, CadVersion::R13 | CadVersion::R14) {
        let mut full = BitWriter::new(version, codepage);
        full.append_bits(&pre);
        full.append_bits(&post_handle);
        let obj_size_pos = full.bit_pos() + 32 + body_main.bit_pos();
        full.write_rl(obj_size_pos as u32);
        full.append_bits(body_main);
        (full, obj_size_pos)
    } else if !version.is_r2010_or_later() {
        let mut full = BitWriter::new(version, codepage);
        full.append_bits(&pre);
        let handle_bits_off = pre.bit_pos() + 32 + post_handle.bit_pos() + body_main.bit_pos()
            + if version.uses_string_stream_dwg() {
                let sb = strings.map(|s| s.bit_pos()).unwrap_or(0);
                if sb > 0 {
                    sb + 1 + if sb >= 0x8000 { 32 } else { 16 }
                } else {
                    1
                }
            } else {
                0
            };
        full.write_rl(handle_bits_off as u32);
        full.append_bits(&post_handle);
        full.append_bits(body_main);
        (full, handle_bits_off)
    } else {
        let mut full = BitWriter::new(version, codepage);
        full.append_bits(&pre);
        full.append_bits(&post_handle);
        full.append_bits(body_main);
        (full, 0)
    };
    let _ = handle_start_bits;

    let (payload_bytes, handle_bits_len) =
        assemble_object_streams(version, codepage, &full_main, strings, handles);

    // Frame with MS (+ UMC for R2010+) and CRC-16
    let mut header_w = BitWriter::new(version, codepage);
    header_w.write_ms(payload_bytes.len() as u32);
    if version.is_r2010_or_later() {
        header_w.write_umc(handle_bits_len as u64);
    }
    let mut out = header_w.into_bytes();
    out.extend_from_slice(&payload_bytes);
    let crc = crc16_dwg(0xC0C1, &out);
    out.extend_from_slice(&crc.to_le_bytes());
    out
}

/// Reads common `AcDbEntity` fields from `frame` and returns `(common, entity_mode)`.
pub fn read_entity_common(frame: &mut ParsedObjectFrame<'_>) -> Result<(EntityCommon, u8)> {
    let ver = frame.main.version;
    let r = &mut frame.main;
    let hr = &mut frame.handles;
    let obj_h = frame.handle;

    let entity_mode = r.read_bb()?;
    let owner_handle = if entity_mode == 0 && hr.remaining_bits() >= 8 {
        hr.read_handle(obj_h)?.1
    } else {
        Handle::NULL
    };

    let num_reactors = r.read_bl_u32()? as usize;
    let mut reactors = Vec::with_capacity(num_reactors.min(4096));
    for _ in 0..num_reactors {
        if hr.remaining_bits() < 8 {
            break;
        }
        reactors.push(hr.read_handle(obj_h)?.1);
    }

    let xdic_missing = if ver >= CadVersion::R2004 {
        r.read_bit()?
    } else {
        false
    };
    let xdic_handle = if !xdic_missing && hr.remaining_bits() >= 8 {
        hr.read_handle(obj_h)?.1
    } else {
        Handle::NULL
    };

    if ver >= CadVersion::R2013 {
        let _has_ds_binary_data = r.read_bit()?;
    }

    if ver <= CadVersion::R14 {
        let layer_handle = if hr.remaining_bits() >= 8 {
            hr.read_handle(obj_h)?.1
        } else {
            Handle::NULL
        };
        let is_bylayer_lt = r.read_bit()?;
        let linetype_handle = if !is_bylayer_lt && hr.remaining_bits() >= 8 {
            hr.read_handle(obj_h)?.1
        } else {
            Handle::NULL
        };
        let no_links = r.read_bit()?;
        if !no_links && hr.remaining_bits() >= 16 {
            let _ = hr.read_handle(obj_h)?;
            let _ = hr.read_handle(obj_h)?;
        }
        let (color, transparency, _) = r.read_en_color()?;
        let ltype_scale = r.read_bd()?;
        let invisible = (r.read_bs()? & 1) != 0;

        let common = EntityCommon {
            handle: frame.handle,
            owner_handle,
            layer: "0".to_string(),
            layer_handle,
            linetype: "BYLAYER".to_string(),
            linetype_handle,
            color,
            lineweight: LineWeight::ByLayer,
            transparency,
            linetype_scale: ltype_scale,
            invisible,
            in_paperspace: entity_mode == 1,
            plotstyle_mode: PlotStyleMode::ByLayer,
            plotstyle_handle: Handle::NULL,
            material_handle: Handle::NULL,
            shadow_mode: 0,
            reactors,
            xdic_handle,
            proxy_graphics: frame.proxy_graphics.clone(),
            xdata: frame.eed.clone(),
        };
        return Ok((common, entity_mode));
    }

    // R2000+
    if ver <= CadVersion::R2000 {
        let no_links = r.read_bit()?;
        if !no_links && hr.remaining_bits() >= 16 {
            let _ = hr.read_handle(obj_h)?;
            let _ = hr.read_handle(obj_h)?;
        }
    }

    let (color, transparency, is_book_color) = r.read_en_color()?;
    if ver >= CadVersion::R2004 && is_book_color && hr.remaining_bits() >= 8 {
        let _color_handle = hr.read_handle(obj_h)?;
    }

    let ltype_scale = r.read_bd()?;
    let layer_handle = if hr.remaining_bits() >= 8 {
        hr.read_handle(obj_h)?.1
    } else {
        Handle::NULL
    };

    let ltype_flags = r.read_bb()?;
    let linetype_handle = if ltype_flags == 3 && hr.remaining_bits() >= 8 {
        hr.read_handle(obj_h)?.1
    } else {
        Handle::NULL
    };

    let (material_flags, material_handle, shadow_mode) = if ver >= CadVersion::R2007 {
        let mf = r.read_bb()?;
        let mh = if mf == 3 && hr.remaining_bits() >= 8 {
            hr.read_handle(obj_h)?.1
        } else {
            Handle::NULL
        };
        let sm = r.read_rc()?;
        (mf, mh, sm)
    } else {
        (0, Handle::NULL, 0)
    };
    let _ = material_flags;

    let plot_flags = r.read_bb()?;
    let plotstyle_handle = if plot_flags == 3 && hr.remaining_bits() >= 8 {
        hr.read_handle(obj_h)?.1
    } else {
        Handle::NULL
    };

    if ver >= CadVersion::R2010 {
        for _ in 0..3 {
            if r.read_bit()? && hr.remaining_bits() >= 8 {
                let _vs_handle = hr.read_handle(obj_h)?;
            }
        }
    }

    let invisible = (r.read_bs()? & 1) != 0;
    let lineweight = LineWeight::from_dwg_index(r.read_rc()?);

    let common = EntityCommon {
        handle: frame.handle,
        owner_handle,
        layer: "0".to_string(),
        layer_handle,
        linetype: match ltype_flags {
            0 => "BYLAYER".to_string(),
            1 => "BYBLOCK".to_string(),
            2 => "CONTINUOUS".to_string(),
            _ => "BYLAYER".to_string(),
        },
        linetype_handle,
        color,
        lineweight,
        transparency,
        linetype_scale: ltype_scale,
        invisible,
        in_paperspace: entity_mode == 1,
        plotstyle_mode: PlotStyleMode::from_u8(plot_flags),
        plotstyle_handle,
        material_handle,
        shadow_mode,
        reactors,
        xdic_handle,
        proxy_graphics: frame.proxy_graphics.clone(),
        xdata: frame.eed.clone(),
    };

    Ok((common, entity_mode))
}

/// Writes common `AcDbEntity` fields into `w`/`strings`/`hw`.
pub fn write_entity_common(
    common: &EntityCommon,
    w: &mut BitWriter,
    strings: Option<&mut BitWriter>,
    hw: &mut BitWriter,
) {
    let _ = strings;
    let ver = w.version;
    let entity_mode = if !common.owner_handle.is_null() {
        0u8
    } else if common.in_paperspace {
        1u8
    } else {
        2u8
    };

    w.write_bb(entity_mode);
    if entity_mode == 0 {
        hw.write_handle(4, common.owner_handle);
    }

    w.write_bl_u32(common.reactors.len() as u32);
    for &rh in &common.reactors {
        hw.write_handle(4, rh);
    }

    if ver >= CadVersion::R2004 {
        w.write_bit(common.xdic_handle.is_null());
    }
    if ver < CadVersion::R2004 || !common.xdic_handle.is_null() {
        hw.write_handle(3, common.xdic_handle);
    }
    if ver >= CadVersion::R2013 {
        w.write_bit(false);
    }

    if ver <= CadVersion::R14 {
        hw.write_handle(5, common.layer_handle);
        let is_bylayer_lt = common.linetype.eq_ignore_ascii_case("BYLAYER")
            && common.linetype_handle.is_null();
        w.write_bit(is_bylayer_lt);
        if !is_bylayer_lt {
            hw.write_handle(5, common.linetype_handle);
        }
        w.write_bit(true); // no_links = true
        w.write_en_color(&common.color, common.transparency);
        w.write_bd(common.linetype_scale);
        w.write_bs(i16::from(common.invisible));
        return;
    }

    if ver <= CadVersion::R2000 {
        w.write_bit(true); // no_links = true
    }

    w.write_en_color(&common.color, common.transparency);
    w.write_bd(common.linetype_scale);

    hw.write_handle(5, common.layer_handle);

    let ltype_flags = if common.linetype.eq_ignore_ascii_case("BYLAYER") {
        0u8
    } else if common.linetype.eq_ignore_ascii_case("BYBLOCK") {
        1u8
    } else if common.linetype.eq_ignore_ascii_case("CONTINUOUS") {
        2u8
    } else {
        3u8
    };
    w.write_bb(ltype_flags);
    if ltype_flags == 3 {
        hw.write_handle(5, common.linetype_handle);
    }

    if ver >= CadVersion::R2007 {
        let mat_flags = if common.material_handle.is_null() { 0u8 } else { 3u8 };
        w.write_bb(mat_flags);
        if mat_flags == 3 {
            hw.write_handle(5, common.material_handle);
        }
        w.write_rc(common.shadow_mode);
    }

    let plot_flags = if common.plotstyle_handle.is_null() {
        common.plotstyle_mode as u8
    } else {
        3u8
    };
    w.write_bb(plot_flags);
    if plot_flags == 3 {
        hw.write_handle(5, common.plotstyle_handle);
    }

    if ver >= CadVersion::R2010 {
        w.write_bit(false);
        w.write_bit(false);
        w.write_bit(false);
    }

    w.write_bs(i16::from(common.invisible));
    w.write_rc(common.lineweight.to_dwg_index());
}

/// Helper skipping optional `num_reactors` + `xdic` handles in non-entity objects' headers.
pub fn read_non_entity_header(
    frame: &mut ParsedObjectFrame<'_>,
) -> Result<(Handle, Vec<Handle>, Handle)> {
    let ver = frame.main.version;
    let r = &mut frame.main;
    let obj_h = frame.handle;
    let hr = &mut frame.handles;
    let owner = if hr.remaining_bits() >= 8 {
        hr.read_handle(obj_h)?.1
    } else {
        Handle::NULL
    };
    let num_reactors = r.read_bl_u32()? as usize;
    let xdic_missing = if ver >= CadVersion::R2004 {
        r.read_bit()?
    } else {
        false
    };
    if ver >= CadVersion::R2013 {
        let _has_ds_binary_data = r.read_bit()?;
    }
    let mut reactors = Vec::with_capacity(num_reactors.min(4096));
    for _ in 0..num_reactors {
        if hr.remaining_bits() < 8 {
            break;
        }
        reactors.push(hr.read_handle(obj_h)?.1);
    }
    let xdic = if !xdic_missing && hr.remaining_bits() >= 8 {
        hr.read_handle(obj_h)?.1
    } else {
        Handle::NULL
    };
    Ok((owner, reactors, xdic))
}

pub fn write_non_entity_header(
    owner: Handle,
    reactors: &[Handle],
    xdic: Handle,
    w: &mut BitWriter,
    hw: &mut BitWriter,
) {
    w.write_bl_u32(reactors.len() as u32);
    if w.version >= CadVersion::R2004 {
        w.write_bit(xdic.is_null());
    }
    if w.version >= CadVersion::R2013 {
        w.write_bit(false);
    }
    hw.write_handle(4, owner);
    for &rh in reactors {
        hw.write_handle(4, rh);
    }
    if w.version < CadVersion::R2004 || !xdic.is_null() {
        hw.write_handle(3, xdic);
    }
}

/// Unused helper checking `Point3` cleanly if downstream requires.
#[allow(dead_code)]
fn _p_unused(_: Point3) {}
