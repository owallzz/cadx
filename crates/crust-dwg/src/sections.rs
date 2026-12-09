//! DWG auxiliary sections: `AcDb:Header`, `AcDb:Classes`, `AcDb:Handles`, `AcDb:SummaryInfo`,
//! `AcDb:Preview`, `AcDb:AuxHeader`, `AcDb:ObjFreeSpace`, `AcDb:Template`, and `AcDb:AcDsPrototype_1b`.

use crate::bitstream::{read_str_from, write_str_to, BitReader, BitWriter};
use crate::crc::crc16_dwg;
use crust_core::classes::ClassDef;
use crust_core::codepage::CodePage;
use crust_core::error::{CadError, Diagnostic, ReadMode, Result};
use crust_core::handle::Handle;
use crust_core::header::{JulianDateTime, PreviewImage, SummaryInfo};
use crust_core::math::{Point2, Point3, Vec3};
use crust_core::objects::AcDsRecord;
use crust_core::style::LineWeight;
use crust_core::version::CadVersion;
use crust_core::Document;
use std::collections::BTreeMap;

const HEADER_SENTINEL_START: [u8; 16] = [
    0xCF, 0x7B, 0x1F, 0x23, 0xFD, 0xDE, 0x38, 0xA9, 0x5F, 0x7C, 0x68, 0xB8, 0x4E, 0x6D, 0x33, 0x5F,
];
const HEADER_SENTINEL_END: [u8; 16] = [
    0x30, 0x84, 0xE0, 0xDC, 0x02, 0x21, 0xC7, 0x56, 0xA0, 0x83, 0x97, 0x47, 0xB1, 0x92, 0xCC, 0xA0,
];
const CLASSES_SENTINEL_START: [u8; 16] = [
    0x8D, 0xA1, 0xC4, 0xB8, 0xC4, 0xA9, 0xF8, 0xC5, 0xC0, 0xDC, 0xF4, 0x5F, 0xE7, 0xCF, 0xB6, 0x8A,
];
const CLASSES_SENTINEL_END: [u8; 16] = [
    0x72, 0x5E, 0x3B, 0x47, 0x3B, 0x56, 0x07, 0x3A, 0x3F, 0x23, 0x0B, 0xA0, 0x18, 0x30, 0x49, 0x75,
];

#[inline]
fn has_extra_rl_in_header_or_classes(ver: CadVersion, maint: u8) -> bool {
    ver >= CadVersion::R2018 || (ver >= CadVersion::R2010 && maint > 3)
}

/// Parses an R13–R2018 sentineled section (`AcDb:Header` or `AcDb:Classes`) into `main`, `strings`,
/// and optional `handles` streams alongside the exclusive `main_end_bits` bit limit.
fn open_section_streams<'a>(
    start_sentinel: &[u8; 16],
    payload: &'a [u8],
    version: CadVersion,
    codepage: CodePage,
    maint: u8,
    has_handles: bool,
) -> Result<(BitReader<'a>, Option<BitReader<'a>>, Option<BitReader<'a>>, usize)> {
    let mut off = if payload.len() >= 16 && &payload[..16] == start_sentinel {
        16usize
    } else {
        0usize
    };
    if off + 4 > payload.len() {
        return Err(CadError::CorruptData("section truncated before RL size".to_string()));
    }
    let size = u32::from_le_bytes(payload[off..off + 4].try_into().unwrap()) as usize;
    off += 4;
    if has_extra_rl_in_header_or_classes(version, maint) {
        if off + 4 > payload.len() {
            return Err(CadError::CorruptData("section truncated before extra RL".to_string()));
        }
        off += 4;
    }
    let slice = &payload[off..];
    if !version.uses_string_stream_dwg() {
        let end_bits = slice.len().min(size).saturating_mul(8);
        return Ok((BitReader::with_bit_limit(slice, end_bits, version, codepage), None, None, end_bits));
    }

    let mut r = BitReader::new(slice, version, codepage);
    let size_in_bits = r.read_rl()? as usize;
    let total_slice_bits = slice.len() * 8;
    let flag_pos = size_in_bits.saturating_sub(1);

    let mut strings = None;
    let mut main_end_bits = size_in_bits.min(total_slice_bits);
    if size_in_bits >= 33 && flag_pos < total_slice_bits {
        let mut sr = BitReader::new(slice, version, codepage);
        sr.set_bit_pos(flag_pos)?;
        if sr.read_bit()? && flag_pos >= 16 {
            let mut len_pos = flag_pos - 16;
            sr.set_bit_pos(len_pos)?;
            let lo = sr.read_rs()?;
            let str_bits = if (lo & 0x8000) != 0 && len_pos >= 16 {
                len_pos -= 16;
                sr.set_bit_pos(len_pos)?;
                let hi = sr.read_rs()?;
                usize::from(lo & 0x7FFF) | (usize::from(hi) << 15)
            } else {
                usize::from(lo)
            };
            if str_bits <= len_pos {
                let str_start = len_pos - str_bits;
                let mut str_r = BitReader::with_bit_limit(slice, len_pos, version, codepage);
                str_r.set_bit_pos(str_start)?;
                strings = Some(str_r);
                main_end_bits = str_start;
            }
        } else {
            main_end_bits = flag_pos;
        }
    }

    let handles = if has_handles {
        let mut hr = BitReader::with_bit_limit(slice, total_slice_bits, version, codepage);
        if size_in_bits <= total_slice_bits {
            hr.set_bit_pos(size_in_bits)?;
        }
        Some(hr)
    } else {
        None
    };

    let mut main_r = BitReader::with_bit_limit(slice, main_end_bits, version, codepage);
    if main_end_bits >= 32 {
        main_r.set_bit_pos(32)?;
    }
    Ok((main_r, strings, handles, main_end_bits))
}

#[allow(clippy::too_many_arguments)]
fn wrap_section_streams(
    start_sentinel: &[u8; 16],
    end_sentinel: &[u8; 16],
    version: CadVersion,
    maint: u8,
    codepage: CodePage,
    main: &BitWriter,
    strings: Option<&BitWriter>,
    handles: Option<&BitWriter>,
    append_r2004_trailer: bool,
) -> Vec<u8> {
    let raw = if version.uses_string_stream_dwg() {
        let mut body = BitWriter::new(version, codepage);
        body.write_rl(0); // placeholder for `RL size_in_bits`
        body.append_bits(main);

        let s_bits = strings.map(|s| s.bit_pos()).unwrap_or(0);
        if s_bits > 0 {
            body.append_bits(strings.unwrap());
            if s_bits >= 0x8000 {
                body.write_rs(((s_bits >> 15) & 0xFFFF) as u16);
                body.write_rs(((s_bits & 0x7FFF) | 0x8000) as u16);
            } else {
                body.write_rs(s_bits as u16);
            }
            body.write_bit(true);
        } else {
            body.write_bit(false);
        }

        let size_in_bits = body.bit_pos() as u32;
        if let Some(hw) = handles {
            body.append_bits(hw);
        }
        let mut raw = body.into_bytes();
        raw[0..4].copy_from_slice(&size_in_bits.to_le_bytes());
        raw
    } else {
        main.clone().into_bytes()
    };

    let mut out = Vec::with_capacity(16 + 8 + raw.len() + 2 + 16 + 8);
    out.extend_from_slice(start_sentinel);
    out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    if has_extra_rl_in_header_or_classes(version, maint) {
        out.extend_from_slice(&0u32.to_le_bytes());
    }
    out.extend_from_slice(&raw);
    let crc = crc16_dwg(0xC0C1, &out[16..]);
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(end_sentinel);
    if append_r2004_trailer && version >= CadVersion::R2004 {
        out.extend_from_slice(&[0u8; 8]);
    }
    out
}

#[inline]
fn read_hdr_h<'a>(main: &mut BitReader<'a>, handles: &mut Option<BitReader<'a>>) -> Result<Handle> {
    let src = handles.as_mut().unwrap_or(main);
    Ok(src.read_handle(Handle::NULL)?.1)
}

#[inline]
fn write_hdr_h(
    main: &mut BitWriter,
    handles: &mut Option<BitWriter>,
    code: u8,
    h: Handle,
) {
    let dst = handles.as_mut().unwrap_or(main);
    dst.write_handle(code, h);
}

// ============================================================================
// AcDb:Header
// ============================================================================

/// Reads `AcDb:Header` into `doc.header` and initializes table control handles cleanly.
pub fn read_header_section(payload: &[u8], doc: &mut Document) -> Result<()> {
    if payload.len() < 8 {
        return Err(CadError::CorruptData("AcDb:Header too short".to_string()));
    }
    let ver = doc.header.version;
    let maint = doc.header.maintenance_version;
    let cp = doc.header.codepage;

    let (mut r, mut ss, mut hs, _end_bits) =
        open_section_streams(&HEADER_SENTINEL_START, payload, ver, cp, maint, true)?;
    if ver >= CadVersion::R2013 {
        doc.header.required_versions = r.read_bll()?;
    }

    // 4 signature bit-doubles + 4 text metadata slots + 2 BL unknowns
    let _ = r.read_bd()?;
    let _ = r.read_bd()?;
    let _ = r.read_bd()?;
    let _ = r.read_bd()?;
    let _ = read_str_from(ss.as_mut(), &mut r)?;
    let _ = read_str_from(ss.as_mut(), &mut r)?;
    let _ = read_str_from(ss.as_mut(), &mut r)?;
    let _ = read_str_from(ss.as_mut(), &mut r)?;
    let _ = r.read_bl()?;
    let _ = r.read_bl()?;
    if ver <= CadVersion::R14 {
        let _ = r.read_bs()?;
    }
    if ver < CadVersion::R2004 {
        let _ = read_hdr_h(&mut r, &mut hs)?;
    }

    let h = &mut doc.header;
    h.dimaso = r.read_bit()?;
    h.dimsho = r.read_bit()?;
    if ver <= CadVersion::R14 {
        let _ = r.read_bit()?; // DIMSAV
    }
    h.plinegen = r.read_bit()?;
    h.orthomode = r.read_bit()?;
    h.regenmode = r.read_bit()?;
    h.fillmode = r.read_bit()?;
    h.qtextmode = r.read_bit()?;
    h.psltscale = r.read_bit()?;
    h.limcheck = r.read_bit()?;
    if ver <= CadVersion::R14 {
        h.blipmode = r.read_bit()?;
    }
    if ver >= CadVersion::R2004 {
        let _ = r.read_bit()?;
    }
    h.usrtimer = r.read_bit()?;
    h.skpoly = r.read_bit()?;
    h.angdir = r.read_bit()?;
    h.splframe = r.read_bit()?;
    if ver <= CadVersion::R14 {
        let _ = r.read_bit()?;
        let _ = r.read_bit()?;
    }
    h.mirrtext = r.read_bit()?;
    h.worldview = r.read_bit()?;
    if ver <= CadVersion::R14 {
        let _ = r.read_bit()?;
    }
    h.tilemode = r.read_bit()?;
    h.plimcheck = r.read_bit()?;
    h.visretain = r.read_bit()?;
    if ver <= CadVersion::R14 {
        let _ = r.read_bit()?;
    }
    h.dispsilh = r.read_bit()?;
    let _pellipse = r.read_bit()?;

    h.proxygraphics = r.read_bs()?;
    if ver <= CadVersion::R14 {
        h.dragmode = r.read_bs()?;
    }
    h.treedepth = r.read_bs()?;
    h.lunits = r.read_bs()?;
    let lp = r.read_bs()?;
    if (0..=8).contains(&lp) {
        h.luprec = lp;
    }
    h.aunits = r.read_bs()?;
    let ap = r.read_bs()?;
    if (0..=8).contains(&ap) {
        h.auprec = ap;
    }
    if ver <= CadVersion::R14 {
        h.osmode = r.read_bs()?;
    }
    h.attmode = r.read_bs()?;
    if ver <= CadVersion::R14 {
        h.coords = r.read_bs()?;
    }
    h.pdmode = r.read_bs()?;
    if ver <= CadVersion::R14 {
        h.pickstyle = r.read_bs()?;
    }
    if ver >= CadVersion::R2004 {
        let _ = r.read_bl()?;
        let _ = r.read_bl()?;
        let _ = r.read_bl()?;
    }
    // USERI1..USERI5
    for _ in 0..5 {
        let _ = r.read_bs()?;
    }
    h.splinesegs = r.read_bs()?;
    h.surfu = r.read_bs()?;
    h.surfv = r.read_bs()?;
    h.surftype = r.read_bs()?;
    h.surftab1 = r.read_bs()?;
    h.surftab2 = r.read_bs()?;
    h.splinetype = r.read_bs()?;
    h.shadedge = r.read_bs()?;
    h.shadedif = r.read_bs()?;
    h.unitmode = r.read_bs()?;
    h.maxactvp = r.read_bs()?;
    let iso = r.read_bs()?;
    if (0..=2047).contains(&iso) {
        h.isolines = iso;
    }
    h.cml_justify = r.read_bs()?;
    let tq = r.read_bs()?;
    if (0..=100).contains(&tq) {
        h.textqlty = tq;
    }

    h.ltscale = r.read_bd()?;
    h.textsize = r.read_bd()?;
    h.tracewid = r.read_bd()?;
    h.sketchinc = r.read_bd()?;
    h.filletrad = r.read_bd()?;
    h.thickness = r.read_bd()?;
    h.angbase = r.read_bd()?;
    h.pdsize = r.read_bd()?;
    h.plinewid = r.read_bd()?;
    // USERR1..USERR5
    for _ in 0..5 {
        let _ = r.read_bd()?;
    }
    h.chamfer_a = r.read_bd()?;
    h.chamfer_b = r.read_bd()?;
    h.chamfer_c = r.read_bd()?;
    h.chamfer_d = r.read_bd()?;
    let f = r.read_bd()?;
    if f > 0.0 && f <= 10.0 {
        h.facetres = f;
    }
    h.cml_scale = r.read_bd()?;
    h.celtscale = r.read_bd()?;

    h.menu = read_str_from(ss.as_mut(), &mut r)?;
    h.tdcreate = JulianDateTime {
        days: r.read_bl_u32()?,
        ms: r.read_bl_u32()?,
    };
    h.tdupdate = JulianDateTime {
        days: r.read_bl_u32()?,
        ms: r.read_bl_u32()?,
    };
    if ver >= CadVersion::R2004 {
        let _ = r.read_bl()?;
        let _ = r.read_bl()?;
        let _ = r.read_bl()?;
    }
    h.tdindwg = JulianDateTime {
        days: r.read_bl_u32()?,
        ms: r.read_bl_u32()?,
    };
    h.tdusrtimer = JulianDateTime {
        days: r.read_bl_u32()?,
        ms: r.read_bl_u32()?,
    };

    h.cecolor = r.read_cmc(ss.as_mut())?;
    // $HANDSEED is always stored in the main stream, even on R2007+
    let (_, handseed) = r.read_handle(Handle::NULL)?;
    h.handseed = handseed;

    h.clayer_handle = read_hdr_h(&mut r, &mut hs)?;
    h.textstyle_handle = read_hdr_h(&mut r, &mut hs)?;
    h.celtype_handle = read_hdr_h(&mut r, &mut hs)?;
    if ver >= CadVersion::R2007 {
        let _cmaterial = read_hdr_h(&mut r, &mut hs)?;
    }
    h.dimstyle_handle = read_hdr_h(&mut r, &mut hs)?;
    h.cmlstyle_handle = read_hdr_h(&mut r, &mut hs)?;
    if ver >= CadVersion::R2000 {
        h.ps_vp_scale = r.read_bd()?;
    }

    h.pinsbase = r.read_3bd()?;
    h.pextmin = r.read_3bd()?;
    h.pextmax = r.read_3bd()?;
    h.plimmin = r.read_2rd()?;
    h.plimmax = r.read_2rd()?;
    h.pelevation = r.read_bd()?;
    h.pucsorg = r.read_3bd()?;
    h.pucsxdir = r.read_3bd()?.to_vec3();
    h.pucsydir = r.read_3bd()?.to_vec3();
    h.pucs_handle = read_hdr_h(&mut r, &mut hs)?;
    if ver >= CadVersion::R2000 {
        let _pucs_orthoref = read_hdr_h(&mut r, &mut hs)?;
        h.pucs_ortho_view = r.read_bs()?;
        h.pucs_base_handle = read_hdr_h(&mut r, &mut hs)?;
        h.pucsorg_top = r.read_3bd()?;
        h.pucsorg_bottom = r.read_3bd()?;
        h.pucsorg_left = r.read_3bd()?;
        h.pucsorg_right = r.read_3bd()?;
        h.pucsorg_front = r.read_3bd()?;
        h.pucsorg_back = r.read_3bd()?;
    }

    h.insbase = r.read_3bd()?;
    h.extmin = r.read_3bd()?;
    h.extmax = r.read_3bd()?;
    h.limmin = r.read_2rd()?;
    h.limmax = r.read_2rd()?;
    h.elevation = r.read_bd()?;
    h.ucsorg = r.read_3bd()?;
    h.ucsxdir = r.read_3bd()?.to_vec3();
    h.ucsydir = r.read_3bd()?.to_vec3();
    h.ucs_handle = read_hdr_h(&mut r, &mut hs)?;
    if ver >= CadVersion::R2000 {
        let _ucs_orthoref = read_hdr_h(&mut r, &mut hs)?;
        h.ucs_ortho_view = r.read_bs()?;
        h.ucs_base_handle = read_hdr_h(&mut r, &mut hs)?;
        h.ucsorg_top = r.read_3bd()?;
        h.ucsorg_bottom = r.read_3bd()?;
        h.ucsorg_left = r.read_3bd()?;
        h.ucsorg_right = r.read_3bd()?;
        h.ucsorg_front = r.read_3bd()?;
        h.ucsorg_back = r.read_3bd()?;
        h.dim.dimpost = read_str_from(ss.as_mut(), &mut r)?;
        h.dim.dimapost = read_str_from(ss.as_mut(), &mut r)?;
    }

    let d = &mut h.dim;
    if ver <= CadVersion::R14 {
        d.dimtol = r.read_bit()?;
        d.dimlim = r.read_bit()?;
        d.dimtih = r.read_bit()?;
        d.dimtoh = r.read_bit()?;
        d.dimse1 = r.read_bit()?;
        d.dimse2 = r.read_bit()?;
        d.dimalt = r.read_bit()?;
        d.dimtofl = r.read_bit()?;
        d.dimsah = r.read_bit()?;
        d.dimtix = r.read_bit()?;
        d.dimsoxd = r.read_bit()?;
        d.dimaltd = i16::from(r.read_rc()?);
        d.dimzin = i16::from(r.read_rc()?);
        d.dimsd1 = r.read_bit()?;
        d.dimsd2 = r.read_bit()?;
        d.dimtolj = i16::from(r.read_rc()?);
        d.dimjust = i16::from(r.read_rc()?);
        d.dimatfit = i16::from(r.read_rc()?);
        d.dimupt = r.read_bit()?;
        d.dimtzin = i16::from(r.read_rc()?);
        d.dimaltz = i16::from(r.read_rc()?);
        d.dimalttz = i16::from(r.read_rc()?);
        d.dimtad = i16::from(r.read_rc()?);
        d.dimlunit = r.read_bs()?;
        d.dimadec = r.read_bs()?;
        d.dimdec = r.read_bs()?;
        d.dimtdec = r.read_bs()?;
        d.dimaltu = r.read_bs()?;
        d.dimalttd = r.read_bs()?;
        d.dimtxsty_handle = read_hdr_h(&mut r, &mut hs)?;
    }

    d.dimscale = r.read_bd()?;
    d.dimasz = r.read_bd()?;
    d.dimexo = r.read_bd()?;
    d.dimdli = r.read_bd()?;
    d.dimexe = r.read_bd()?;
    d.dimrnd = r.read_bd()?;
    d.dimdle = r.read_bd()?;
    d.dimtp = r.read_bd()?;
    d.dimtm = r.read_bd()?;
    if ver >= CadVersion::R2007 {
        d.dimfxl = r.read_bd()?;
        d.dimjogang = r.read_bd()?;
        d.dimtfill = r.read_bs()?;
        d.dimtfillclr = r.read_cmc(ss.as_mut())?;
    }
    if ver >= CadVersion::R2000 {
        d.dimtol = r.read_bit()?;
        d.dimlim = r.read_bit()?;
        d.dimtih = r.read_bit()?;
        d.dimtoh = r.read_bit()?;
        d.dimse1 = r.read_bit()?;
        d.dimse2 = r.read_bit()?;
        d.dimtad = r.read_bs()?;
        d.dimzin = r.read_bs()?;
        d.dimazin = r.read_bs()?;
    }
    if ver >= CadVersion::R2007 {
        d.dimarcsym = r.read_bs()?;
    }
    d.dimtxt = r.read_bd()?;
    d.dimcen = r.read_bd()?;
    d.dimtsz = r.read_bd()?;
    d.dimaltf = r.read_bd()?;
    d.dimlfac = r.read_bd()?;
    d.dimtvp = r.read_bd()?;
    d.dimtfac = r.read_bd()?;
    d.dimgap = r.read_bd()?;
    if ver <= CadVersion::R14 {
        d.dimpost = read_str_from(ss.as_mut(), &mut r)?;
        d.dimapost = read_str_from(ss.as_mut(), &mut r)?;
        d.dimblk = read_str_from(ss.as_mut(), &mut r)?;
        d.dimblk1 = read_str_from(ss.as_mut(), &mut r)?;
        d.dimblk2 = read_str_from(ss.as_mut(), &mut r)?;
    }
    if ver >= CadVersion::R2000 {
        let _dimaltrnd = r.read_bd()?;
        d.dimalt = r.read_bit()?;
        d.dimaltd = r.read_bs()?;
        d.dimtofl = r.read_bit()?;
        d.dimsah = r.read_bit()?;
        d.dimtix = r.read_bit()?;
        d.dimsoxd = r.read_bit()?;
    }
    d.dimclrd = r.read_cmc(ss.as_mut())?;
    d.dimclre = r.read_cmc(ss.as_mut())?;
    d.dimclrt = r.read_cmc(ss.as_mut())?;
    if ver >= CadVersion::R2000 {
        d.dimadec = r.read_bs()?;
        d.dimdec = r.read_bs()?;
        d.dimtdec = r.read_bs()?;
        d.dimaltu = r.read_bs()?;
        d.dimalttd = r.read_bs()?;
        d.dimaunit = r.read_bs()?;
        d.dimfrac = r.read_bs()?;
        d.dimlunit = r.read_bs()?;
        d.dimdsep = char::from_u32(r.read_bs()? as u16 as u32).unwrap_or('.');
        d.dimtmove = r.read_bs()?;
        d.dimjust = r.read_bs()?;
        d.dimsd1 = r.read_bit()?;
        d.dimsd2 = r.read_bit()?;
        d.dimtolj = r.read_bs()?;
        d.dimtzin = r.read_bs()?;
        d.dimaltz = r.read_bs()?;
        d.dimalttz = r.read_bs()?;
        d.dimupt = r.read_bit()?;
        d.dimatfit = r.read_bs()?;
    }
    if ver >= CadVersion::R2007 {
        d.dimfxlon = r.read_bit()?;
    }
    if ver >= CadVersion::R2010 {
        d.dimtxtdirection = r.read_bit()?;
        d.dimaltmzf = r.read_bd()?;
        d.dimaltmzs = read_str_from(ss.as_mut(), &mut r)?;
        d.dimmzf = r.read_bd()?;
        d.dimmzs = read_str_from(ss.as_mut(), &mut r)?;
    }
    if ver >= CadVersion::R2000 {
        d.dimtxsty_handle = read_hdr_h(&mut r, &mut hs)?;
        d.dimldrblk_handle = read_hdr_h(&mut r, &mut hs)?;
        d.dimblk_handle = read_hdr_h(&mut r, &mut hs)?;
        d.dimblk1_handle = read_hdr_h(&mut r, &mut hs)?;
        d.dimblk2_handle = read_hdr_h(&mut r, &mut hs)?;
    }
    if ver >= CadVersion::R2007 {
        d.dimltype_handle = read_hdr_h(&mut r, &mut hs)?;
        d.dimltex1_handle = read_hdr_h(&mut r, &mut hs)?;
        d.dimltex2_handle = read_hdr_h(&mut r, &mut hs)?;
    }
    if ver >= CadVersion::R2000 {
        d.dimlwd = LineWeight::from_dwg_index((r.read_bs()? & 0xFF) as u8);
        d.dimlwe = LineWeight::from_dwg_index((r.read_bs()? & 0xFF) as u8);
    }

    let blk_ctrl = read_hdr_h(&mut r, &mut hs)?;
    let lay_ctrl = read_hdr_h(&mut r, &mut hs)?;
    let sty_ctrl = read_hdr_h(&mut r, &mut hs)?;
    let ltp_ctrl = read_hdr_h(&mut r, &mut hs)?;
    let vw_ctrl = read_hdr_h(&mut r, &mut hs)?;
    let ucs_ctrl = read_hdr_h(&mut r, &mut hs)?;
    let vp_ctrl = read_hdr_h(&mut r, &mut hs)?;
    let app_ctrl = read_hdr_h(&mut r, &mut hs)?;
    let dim_ctrl = read_hdr_h(&mut r, &mut hs)?;
    if ver <= CadVersion::R2000 {
        let _vp_ent_hdr_ctrl = read_hdr_h(&mut r, &mut hs)?;
    }
    let _acad_group = read_hdr_h(&mut r, &mut hs)?;
    let _acad_mlinestyle = read_hdr_h(&mut r, &mut hs)?;
    let nod = read_hdr_h(&mut r, &mut hs)?;

    if ver >= CadVersion::R2000 {
        let _tstackalign = r.read_bs()?;
        let _tstacksize = r.read_bs()?;
        h.hyperlink_base = read_str_from(ss.as_mut(), &mut r)?;
        h.stylesheet = read_str_from(ss.as_mut(), &mut r)?;
        let _layouts_dict = read_hdr_h(&mut r, &mut hs)?;
        let _plotsettings_dict = read_hdr_h(&mut r, &mut hs)?;
        let _plotstyles_dict = read_hdr_h(&mut r, &mut hs)?;
    }
    if ver >= CadVersion::R2004 {
        let _materials_dict = read_hdr_h(&mut r, &mut hs)?;
        let _colors_dict = read_hdr_h(&mut r, &mut hs)?;
    }
    if ver >= CadVersion::R2007 {
        let _visualstyle_dict = read_hdr_h(&mut r, &mut hs)?;
        if ver >= CadVersion::R2013 {
            let _unknown_dict = read_hdr_h(&mut r, &mut hs)?;
        }
    }
    if ver >= CadVersion::R2000 {
        let flags = r.read_bl_u32()?;
        h.celweight = LineWeight::from_dwg_index((flags & 0x1F) as u8);
        h.xedit = (flags & 0x0400) == 0;
        h.extnames = (flags & 0x0800) != 0;
        h.olestartup = (flags & 0x4000) != 0;
        h.insunits = r.read_bs()?;
        let cepsntype_raw = r.read_bs()?;
        h.cepsntype = crust_core::style::PlotStyleMode::from_u8(cepsntype_raw as u8);
        if h.cepsntype == crust_core::style::PlotStyleMode::ByObjectId {
            h.cepsnid_handle = read_hdr_h(&mut r, &mut hs)?;
        }
        h.fingerprint_guid = read_str_from(ss.as_mut(), &mut r)?;
        h.version_guid = read_str_from(ss.as_mut(), &mut r)?;
    }
    if ver >= CadVersion::R2004 {
        h.sortents = r.read_rc()?;
        h.indexctl = r.read_rc()?;
        h.hide_text = r.read_rc()?;
        h.xclipframe = r.read_rc()?;
        let _dimassoc = r.read_rc()?;
        h.halo_gap = r.read_rc()?;
        h.obscolor = r.read_bs()?;
        h.intersect_color = r.read_bs()?;
        h.obsltype = r.read_rc()? as i16;
        h.intersect_display = r.read_rc()?;
        h.project_name = read_str_from(ss.as_mut(), &mut r)?;
    }

    // PAPER_SPACE, MODEL_SPACE, BYLAYER, BYBLOCK, CONTINUOUS
    let _paper_space_blk = read_hdr_h(&mut r, &mut hs)?;
    let _model_space_blk = read_hdr_h(&mut r, &mut hs)?;
    let _bylayer_lt = read_hdr_h(&mut r, &mut hs)?;
    let _byblock_lt = read_hdr_h(&mut r, &mut hs)?;
    let _continuous_lt = read_hdr_h(&mut r, &mut hs)?;

    if ver >= CadVersion::R2007 {
        h.cameradisp = r.read_bit()?;
        let _ = r.read_bl()?;
        let _ = r.read_bl()?;
        let _ = r.read_bd()?;
        let sps = r.read_bd()?;
        if (1.0..=30.0).contains(&sps) {
            h.steps_per_sec = sps;
        }
        h.step_size = r.read_bd()?;
        h.dwg_3d_real_preview = r.read_bd()?;
        h.lens_length = r.read_bd()?;
        h.camera_height = r.read_bd()?;
        h.solid_history = r.read_rc()?;
        h.show_hist = r.read_rc()?;
        let _psolwidth = r.read_bd()?;
        let _psolheight = r.read_bd()?;
        let _loftang1 = r.read_bd()?;
        let _loftang2 = r.read_bd()?;
        let _loftmag1 = r.read_bd()?;
        let _loftmag2 = r.read_bd()?;
        let _loftparam = r.read_bs()?;
        let _loftnormals = r.read_rc()?;
        h.latitude = r.read_bd()?;
        h.longitude = r.read_bd()?;
        h.north_direction = r.read_bd()?;
        h.time_zone = r.read_bl()?;
        h.light_glyph_display = r.read_rc()?;
        h.tile_mode_light_synch = r.read_rc()?;
        h.dwfframe = r.read_rc()?;
        h.dgnframe = r.read_rc()?;
        let _ = r.read_bit()?;
        let _interfere_cmc = r.read_cmc(ss.as_mut())?;
        h.interfere_obj_vs_handle = read_hdr_h(&mut r, &mut hs)?;
        h.interfere_vp_vs_handle = read_hdr_h(&mut r, &mut hs)?;
        h.dragvs_handle = read_hdr_h(&mut r, &mut hs)?;
        h.cshadow = r.read_rc()?;
        h.shadow_plane_location = r.read_bd()?;
    }

    doc.handles.set_seed(handseed);
    doc.root_dictionary_handle = nod;
    doc.blocks.handle = blk_ctrl;
    doc.layers.handle = lay_ctrl;
    doc.text_styles.handle = sty_ctrl;
    doc.linetypes.handle = ltp_ctrl;
    doc.views.handle = vw_ctrl;
    doc.ucs_table.handle = ucs_ctrl;
    doc.vports.handle = vp_ctrl;
    doc.app_ids.handle = app_ctrl;
    doc.dim_styles.handle = dim_ctrl;

    Ok(())
}

/// Serializes `doc.header` and control handles into `AcDb:Header`.
pub fn write_header_section(doc: &Document, version: CadVersion) -> Vec<u8> {
    let h = &doc.header;
    let maint = h.maintenance_version;
    let cp = h.codepage;
    let mut w = BitWriter::new(version, cp);
    let mut ss = BitWriter::new(version, cp);
    let mut hw = if version.uses_string_stream_dwg() {
        Some(BitWriter::new(version, cp))
    } else {
        None
    };

    if version >= CadVersion::R2013 {
        w.write_bll(h.required_versions);
    }

    w.write_bd(412_148_564_080.4);
    w.write_bd(1.0);
    w.write_bd(1.0);
    w.write_bd(1.0);
    if version.uses_string_stream_dwg() {
        ss.write_tu("");
        ss.write_tu("");
        ss.write_tu("");
        ss.write_tu("");
    } else {
        w.write_tv("");
        w.write_tv("");
        w.write_tv("");
        w.write_tv("");
    }
    w.write_bl(0);
    w.write_bl(0);
    if version <= CadVersion::R14 {
        w.write_bs(0);
    }
    if version < CadVersion::R2004 {
        write_hdr_h(&mut w, &mut hw, 5, Handle::NULL);
    }

    w.write_bit(h.dimaso);
    w.write_bit(h.dimsho);
    if version <= CadVersion::R14 {
        w.write_bit(false);
    }
    w.write_bit(h.plinegen);
    w.write_bit(h.orthomode);
    w.write_bit(h.regenmode);
    w.write_bit(h.fillmode);
    w.write_bit(h.qtextmode);
    w.write_bit(h.psltscale);
    w.write_bit(h.limcheck);
    if version <= CadVersion::R14 {
        w.write_bit(h.blipmode);
    }
    if version >= CadVersion::R2004 {
        w.write_bit(false);
    }
    w.write_bit(h.usrtimer);
    w.write_bit(h.skpoly);
    w.write_bit(h.angdir);
    w.write_bit(h.splframe);
    if version <= CadVersion::R14 {
        w.write_bit(false);
        w.write_bit(false);
    }
    w.write_bit(h.mirrtext);
    w.write_bit(h.worldview);
    if version <= CadVersion::R14 {
        w.write_bit(false);
    }
    w.write_bit(h.tilemode);
    w.write_bit(h.plimcheck);
    w.write_bit(h.visretain);
    if version <= CadVersion::R14 {
        w.write_bit(false);
    }
    w.write_bit(h.dispsilh);
    w.write_bit(false); // pellipse

    w.write_bs(h.proxygraphics);
    if version <= CadVersion::R14 {
        w.write_bs(h.dragmode);
    }
    w.write_bs(h.treedepth);
    w.write_bs(h.lunits);
    w.write_bs(h.luprec);
    w.write_bs(h.aunits);
    w.write_bs(h.auprec);
    if version <= CadVersion::R14 {
        w.write_bs(h.osmode);
    }
    w.write_bs(h.attmode);
    if version <= CadVersion::R14 {
        w.write_bs(h.coords);
    }
    w.write_bs(h.pdmode);
    if version <= CadVersion::R14 {
        w.write_bs(h.pickstyle);
    }
    if version >= CadVersion::R2004 {
        w.write_bl(0);
        w.write_bl(0);
        w.write_bl(0);
    }
    for _ in 0..5 {
        w.write_bs(0);
    }
    w.write_bs(h.splinesegs);
    w.write_bs(h.surfu);
    w.write_bs(h.surfv);
    w.write_bs(h.surftype);
    w.write_bs(h.surftab1);
    w.write_bs(h.surftab2);
    w.write_bs(h.splinetype);
    w.write_bs(h.shadedge);
    w.write_bs(h.shadedif);
    w.write_bs(h.unitmode);
    w.write_bs(h.maxactvp);
    w.write_bs(h.isolines);
    w.write_bs(h.cml_justify);
    w.write_bs(h.textqlty);

    w.write_bd(h.ltscale);
    w.write_bd(h.textsize);
    w.write_bd(h.tracewid);
    w.write_bd(h.sketchinc);
    w.write_bd(h.filletrad);
    w.write_bd(h.thickness);
    w.write_bd(h.angbase);
    w.write_bd(h.pdsize);
    w.write_bd(h.plinewid);
    for _ in 0..5 {
        w.write_bd(0.0);
    }
    w.write_bd(h.chamfer_a);
    w.write_bd(h.chamfer_b);
    w.write_bd(h.chamfer_c);
    w.write_bd(h.chamfer_d);
    w.write_bd(h.facetres);
    w.write_bd(h.cml_scale);
    w.write_bd(h.celtscale);

    let mut ss_mut = if version.uses_string_stream_dwg() {
        Some(&mut ss)
    } else {
        None
    };
    write_str_to(ss_mut.as_deref_mut(), &mut w, &h.menu);
    w.write_bl_u32(h.tdcreate.days);
    w.write_bl_u32(h.tdcreate.ms);
    w.write_bl_u32(h.tdupdate.days);
    w.write_bl_u32(h.tdupdate.ms);
    if version >= CadVersion::R2004 {
        w.write_bl(0);
        w.write_bl(0);
        w.write_bl(0);
    }
    w.write_bl_u32(h.tdindwg.days);
    w.write_bl_u32(h.tdindwg.ms);
    w.write_bl_u32(h.tdusrtimer.days);
    w.write_bl_u32(h.tdusrtimer.ms);

    w.write_cmc(&h.cecolor, ss_mut.as_deref_mut());
    let seed = Handle(h.handseed.0.max(doc.handles.seed().0));
    w.write_handle(0, seed);

    write_hdr_h(&mut w, &mut hw, 5, h.clayer_handle);
    write_hdr_h(&mut w, &mut hw, 5, h.textstyle_handle);
    write_hdr_h(&mut w, &mut hw, 5, h.celtype_handle);
    if version >= CadVersion::R2007 {
        write_hdr_h(&mut w, &mut hw, 5, Handle::NULL);
    }
    write_hdr_h(&mut w, &mut hw, 5, h.dimstyle_handle);
    write_hdr_h(&mut w, &mut hw, 5, h.cmlstyle_handle);
    if version >= CadVersion::R2000 {
        w.write_bd(h.ps_vp_scale);
    }

    w.write_3bd(h.pinsbase);
    w.write_3bd(h.pextmin);
    w.write_3bd(h.pextmax);
    w.write_2rd(h.plimmin);
    w.write_2rd(h.plimmax);
    w.write_bd(h.pelevation);
    w.write_3bd(h.pucsorg);
    w.write_3bd(h.pucsxdir.to_point3());
    w.write_3bd(h.pucsydir.to_point3());
    write_hdr_h(&mut w, &mut hw, 5, h.pucs_handle);
    if version >= CadVersion::R2000 {
        write_hdr_h(&mut w, &mut hw, 5, Handle::NULL);
        w.write_bs(h.pucs_ortho_view);
        write_hdr_h(&mut w, &mut hw, 5, h.pucs_base_handle);
        w.write_3bd(h.pucsorg_top);
        w.write_3bd(h.pucsorg_bottom);
        w.write_3bd(h.pucsorg_left);
        w.write_3bd(h.pucsorg_right);
        w.write_3bd(h.pucsorg_front);
        w.write_3bd(h.pucsorg_back);
    }

    w.write_3bd(h.insbase);
    w.write_3bd(h.extmin);
    w.write_3bd(h.extmax);
    w.write_2rd(h.limmin);
    w.write_2rd(h.limmax);
    w.write_bd(h.elevation);
    w.write_3bd(h.ucsorg);
    w.write_3bd(h.ucsxdir.to_point3());
    w.write_3bd(h.ucsydir.to_point3());
    write_hdr_h(&mut w, &mut hw, 5, h.ucs_handle);
    if version >= CadVersion::R2000 {
        write_hdr_h(&mut w, &mut hw, 5, Handle::NULL);
        w.write_bs(h.ucs_ortho_view);
        write_hdr_h(&mut w, &mut hw, 5, h.ucs_base_handle);
        w.write_3bd(h.ucsorg_top);
        w.write_3bd(h.ucsorg_bottom);
        w.write_3bd(h.ucsorg_left);
        w.write_3bd(h.ucsorg_right);
        w.write_3bd(h.ucsorg_front);
        w.write_3bd(h.ucsorg_back);
        write_str_to(ss_mut.as_deref_mut(), &mut w, &h.dim.dimpost);
        write_str_to(ss_mut.as_deref_mut(), &mut w, &h.dim.dimapost);
    }

    let d = &h.dim;
    if version <= CadVersion::R14 {
        w.write_bit(d.dimtol);
        w.write_bit(d.dimlim);
        w.write_bit(d.dimtih);
        w.write_bit(d.dimtoh);
        w.write_bit(d.dimse1);
        w.write_bit(d.dimse2);
        w.write_bit(d.dimalt);
        w.write_bit(d.dimtofl);
        w.write_bit(d.dimsah);
        w.write_bit(d.dimtix);
        w.write_bit(d.dimsoxd);
        w.write_rc(d.dimaltd as u8);
        w.write_rc(d.dimzin as u8);
        w.write_bit(d.dimsd1);
        w.write_bit(d.dimsd2);
        w.write_rc(d.dimtolj as u8);
        w.write_rc(d.dimjust as u8);
        w.write_rc(d.dimatfit as u8);
        w.write_bit(d.dimupt);
        w.write_rc(d.dimtzin as u8);
        w.write_rc(d.dimaltz as u8);
        w.write_rc(d.dimalttz as u8);
        w.write_rc(d.dimtad as u8);
        w.write_bs(d.dimlunit);
        w.write_bs(d.dimadec);
        w.write_bs(d.dimdec);
        w.write_bs(d.dimtdec);
        w.write_bs(d.dimaltu);
        w.write_bs(d.dimalttd);
        write_hdr_h(&mut w, &mut hw, 5, d.dimtxsty_handle);
    }

    w.write_bd(d.dimscale);
    w.write_bd(d.dimasz);
    w.write_bd(d.dimexo);
    w.write_bd(d.dimdli);
    w.write_bd(d.dimexe);
    w.write_bd(d.dimrnd);
    w.write_bd(d.dimdle);
    w.write_bd(d.dimtp);
    w.write_bd(d.dimtm);
    if version >= CadVersion::R2007 {
        w.write_bd(d.dimfxl);
        w.write_bd(d.dimjogang);
        w.write_bs(d.dimtfill);
        w.write_cmc(&d.dimtfillclr, ss_mut.as_deref_mut());
    }
    if version >= CadVersion::R2000 {
        w.write_bit(d.dimtol);
        w.write_bit(d.dimlim);
        w.write_bit(d.dimtih);
        w.write_bit(d.dimtoh);
        w.write_bit(d.dimse1);
        w.write_bit(d.dimse2);
        w.write_bs(d.dimtad);
        w.write_bs(d.dimzin);
        w.write_bs(d.dimazin);
    }
    if version >= CadVersion::R2007 {
        w.write_bs(d.dimarcsym);
    }
    w.write_bd(d.dimtxt);
    w.write_bd(d.dimcen);
    w.write_bd(d.dimtsz);
    w.write_bd(d.dimaltf);
    w.write_bd(d.dimlfac);
    w.write_bd(d.dimtvp);
    w.write_bd(d.dimtfac);
    w.write_bd(d.dimgap);
    if version <= CadVersion::R14 {
        write_str_to(ss_mut.as_deref_mut(), &mut w, &d.dimpost);
        write_str_to(ss_mut.as_deref_mut(), &mut w, &d.dimapost);
        write_str_to(ss_mut.as_deref_mut(), &mut w, &d.dimblk);
        write_str_to(ss_mut.as_deref_mut(), &mut w, &d.dimblk1);
        write_str_to(ss_mut.as_deref_mut(), &mut w, &d.dimblk2);
    }
    if version >= CadVersion::R2000 {
        w.write_bd(0.0); // dimaltrnd
        w.write_bit(d.dimalt);
        w.write_bs(d.dimaltd);
        w.write_bit(d.dimtofl);
        w.write_bit(d.dimsah);
        w.write_bit(d.dimtix);
        w.write_bit(d.dimsoxd);
    }
    w.write_cmc(&d.dimclrd, ss_mut.as_deref_mut());
    w.write_cmc(&d.dimclre, ss_mut.as_deref_mut());
    w.write_cmc(&d.dimclrt, ss_mut.as_deref_mut());
    if version >= CadVersion::R2000 {
        w.write_bs(d.dimadec);
        w.write_bs(d.dimdec);
        w.write_bs(d.dimtdec);
        w.write_bs(d.dimaltu);
        w.write_bs(d.dimalttd);
        w.write_bs(d.dimaunit);
        w.write_bs(d.dimfrac);
        w.write_bs(d.dimlunit);
        w.write_bs(d.dimdsep as i16);
        w.write_bs(d.dimtmove);
        w.write_bs(d.dimjust);
        w.write_bit(d.dimsd1);
        w.write_bit(d.dimsd2);
        w.write_bs(d.dimtolj);
        w.write_bs(d.dimtzin);
        w.write_bs(d.dimaltz);
        w.write_bs(d.dimalttz);
        w.write_bit(d.dimupt);
        w.write_bs(d.dimatfit);
    }
    if version >= CadVersion::R2007 {
        w.write_bit(d.dimfxlon);
    }
    if version >= CadVersion::R2010 {
        w.write_bit(d.dimtxtdirection);
        w.write_bd(d.dimaltmzf);
        write_str_to(ss_mut.as_deref_mut(), &mut w, &d.dimaltmzs);
        w.write_bd(d.dimmzf);
        write_str_to(ss_mut.as_deref_mut(), &mut w, &d.dimmzs);
    }
    if version >= CadVersion::R2000 {
        write_hdr_h(&mut w, &mut hw, 5, d.dimtxsty_handle);
        write_hdr_h(&mut w, &mut hw, 5, d.dimldrblk_handle);
        write_hdr_h(&mut w, &mut hw, 5, d.dimblk_handle);
        write_hdr_h(&mut w, &mut hw, 5, d.dimblk1_handle);
        write_hdr_h(&mut w, &mut hw, 5, d.dimblk2_handle);
    }
    if version >= CadVersion::R2007 {
        write_hdr_h(&mut w, &mut hw, 5, d.dimltype_handle);
        write_hdr_h(&mut w, &mut hw, 5, d.dimltex1_handle);
        write_hdr_h(&mut w, &mut hw, 5, d.dimltex2_handle);
    }
    if version >= CadVersion::R2000 {
        w.write_bs(i16::from(d.dimlwd.to_dwg_index()));
        w.write_bs(i16::from(d.dimlwe.to_dwg_index()));
    }

    let dict_entry = |name: &str| -> Handle {
        doc.object(doc.root_dictionary_handle)
            .and_then(|o| match &o.kind {
                crust_core::objects::CadObjectKind::Dictionary(d) => d.entries.get(name).copied(),
                _ => None,
            })
            .unwrap_or(Handle::NULL)
    };

    write_hdr_h(&mut w, &mut hw, 3, doc.blocks.handle);
    write_hdr_h(&mut w, &mut hw, 3, doc.layers.handle);
    write_hdr_h(&mut w, &mut hw, 3, doc.text_styles.handle);
    write_hdr_h(&mut w, &mut hw, 3, doc.linetypes.handle);
    write_hdr_h(&mut w, &mut hw, 3, doc.views.handle);
    write_hdr_h(&mut w, &mut hw, 3, doc.ucs_table.handle);
    write_hdr_h(&mut w, &mut hw, 3, doc.vports.handle);
    write_hdr_h(&mut w, &mut hw, 3, doc.app_ids.handle);
    write_hdr_h(&mut w, &mut hw, 3, doc.dim_styles.handle);
    if version <= CadVersion::R2000 {
        write_hdr_h(&mut w, &mut hw, 3, Handle::NULL);
    }
    write_hdr_h(&mut w, &mut hw, 5, dict_entry("ACAD_GROUP"));
    write_hdr_h(&mut w, &mut hw, 5, dict_entry("ACAD_MLINESTYLE"));
    write_hdr_h(&mut w, &mut hw, 3, doc.root_dictionary_handle);

    if version >= CadVersion::R2000 {
        w.write_bs(1); // TSTACKALIGN
        w.write_bs(70); // TSTACKSIZE
        write_str_to(ss_mut.as_deref_mut(), &mut w, &h.hyperlink_base);
        write_str_to(ss_mut.as_deref_mut(), &mut w, &h.stylesheet);
        write_hdr_h(&mut w, &mut hw, 5, dict_entry("ACAD_LAYOUT"));
        write_hdr_h(&mut w, &mut hw, 5, dict_entry("ACAD_PLOTSETTINGS"));
        write_hdr_h(&mut w, &mut hw, 5, dict_entry("ACAD_PLOTSTYLENAME"));
    }
    if version >= CadVersion::R2004 {
        write_hdr_h(&mut w, &mut hw, 5, dict_entry("ACAD_MATERIAL"));
        write_hdr_h(&mut w, &mut hw, 5, dict_entry("ACAD_COLOR"));
    }
    if version >= CadVersion::R2007 {
        write_hdr_h(&mut w, &mut hw, 5, dict_entry("ACAD_VISUALSTYLE"));
        if version >= CadVersion::R2013 {
            write_hdr_h(&mut w, &mut hw, 5, Handle::NULL);
        }
    }
    if version >= CadVersion::R2000 {
        let mut flags = u32::from(h.celweight.to_dwg_index() & 0x1F);
        if !h.xedit {
            flags |= 0x0400;
        }
        if h.extnames {
            flags |= 0x0800;
        }
        if h.olestartup {
            flags |= 0x4000;
        }
        w.write_bl_u32(flags);
        w.write_bs(h.insunits);
        w.write_bs(h.cepsntype as u8 as i16);
        if h.cepsntype == crust_core::style::PlotStyleMode::ByObjectId {
            write_hdr_h(&mut w, &mut hw, 5, h.cepsnid_handle);
        }
        write_str_to(ss_mut.as_deref_mut(), &mut w, &h.fingerprint_guid);
        write_str_to(ss_mut.as_deref_mut(), &mut w, &h.version_guid);
    }
    if version >= CadVersion::R2004 {
        w.write_rc(h.sortents);
        w.write_rc(h.indexctl);
        w.write_rc(h.hide_text);
        w.write_rc(h.xclipframe);
        w.write_rc(2); // DIMASSOC
        w.write_rc(h.halo_gap);
        w.write_bs(h.obscolor);
        w.write_bs(h.intersect_color);
        w.write_rc(h.obsltype as u8);
        w.write_rc(h.intersect_display);
        write_str_to(ss_mut.as_deref_mut(), &mut w, &h.project_name);
    }

    let paper_space_h = doc
        .blocks
        .get_by_name("*Paper_Space")
        .or_else(|| doc.blocks.get_by_name("*PAPER_SPACE"))
        .map_or(Handle::NULL, |b| b.handle);
    let model_space_h = doc
        .blocks
        .get_by_name("*Model_Space")
        .or_else(|| doc.blocks.get_by_name("*MODEL_SPACE"))
        .map_or(Handle::NULL, |b| b.handle);
    let bylayer_h = doc
        .linetypes
        .get_by_name("ByLayer")
        .or_else(|| doc.linetypes.get_by_name("BYLAYER"))
        .map_or(Handle::NULL, |l| l.handle);
    let byblock_h = doc
        .linetypes
        .get_by_name("ByBlock")
        .or_else(|| doc.linetypes.get_by_name("BYBLOCK"))
        .map_or(Handle::NULL, |l| l.handle);
    let cont_h = doc
        .linetypes
        .get_by_name("Continuous")
        .or_else(|| doc.linetypes.get_by_name("CONTINUOUS"))
        .map_or(Handle::NULL, |l| l.handle);

    write_hdr_h(&mut w, &mut hw, 5, paper_space_h);
    write_hdr_h(&mut w, &mut hw, 5, model_space_h);
    write_hdr_h(&mut w, &mut hw, 5, bylayer_h);
    write_hdr_h(&mut w, &mut hw, 5, byblock_h);
    write_hdr_h(&mut w, &mut hw, 5, cont_h);

    if version >= CadVersion::R2007 {
        w.write_bit(h.cameradisp);
        w.write_bl(0);
        w.write_bl(0);
        w.write_bd(0.0);
        w.write_bd(h.steps_per_sec);
        w.write_bd(h.step_size);
        w.write_bd(h.dwg_3d_real_preview);
        w.write_bd(h.lens_length);
        w.write_bd(h.camera_height);
        w.write_rc(h.solid_history);
        w.write_rc(h.show_hist);
        w.write_bd(0.25);
        w.write_bd(4.0);
        w.write_bd(core::f64::consts::FRAC_PI_2);
        w.write_bd(core::f64::consts::FRAC_PI_2);
        w.write_bd(0.0);
        w.write_bd(0.0);
        w.write_bs(7);
        w.write_rc(1);
        w.write_bd(h.latitude);
        w.write_bd(h.longitude);
        w.write_bd(h.north_direction);
        w.write_bl(h.time_zone);
        w.write_rc(h.light_glyph_display);
        w.write_rc(h.tile_mode_light_synch);
        w.write_rc(h.dwfframe);
        w.write_rc(h.dgnframe);
        w.write_bit(false);
        w.write_cmc(&crust_core::style::Color::from_dxf_aci(h.intersect_color), ss_mut.as_deref_mut());
        write_hdr_h(&mut w, &mut hw, 5, h.interfere_obj_vs_handle);
        write_hdr_h(&mut w, &mut hw, 5, h.interfere_vp_vs_handle);
        write_hdr_h(&mut w, &mut hw, 5, h.dragvs_handle);
        w.write_rc(h.cshadow);
        w.write_bd(h.shadow_plane_location);
    }

    let _ = ss_mut;
    let ss_opt = if version.uses_string_stream_dwg() {
        Some(&ss)
    } else {
        None
    };
    wrap_section_streams(
        &HEADER_SENTINEL_START,
        &HEADER_SENTINEL_END,
        version,
        maint,
        cp,
        &w,
        ss_opt,
        hw.as_ref(),
        false,
    )
}

// Keep unused imports silent if any math helpers are used later in extended header blocks
#[allow(dead_code)]
fn _math_check(_: Point2, _: Point3, _: Vec3) {}

// ============================================================================
// AcDb:Classes
// ============================================================================

/// Reads `AcDb:Classes` into `doc.classes`.
pub fn read_classes_section(payload: &[u8], doc: &mut Document) -> Result<()> {
    if payload.len() < 8 {
        return Ok(());
    }
    let ver = doc.header.version;
    let maint = doc.header.maintenance_version;
    let cp = doc.header.codepage;

    let (mut r, mut ss, _, main_end_bits) =
        open_section_streams(&CLASSES_SENTINEL_START, payload, ver, cp, maint, false)?;
    if ver >= CadVersion::R2004 {
        let _max_cls_num = r.read_bs()?;
        let _ = r.read_rc()?;
        let _ = r.read_rc()?;
        let _ = r.read_bit()?;
    }

    while r.bit_pos() + 16 <= main_end_bits {
        let Ok(class_number) = r.read_bs_u16() else {
            break;
        };
        if class_number < 500 {
            break;
        }
        let proxy_flags = r.read_bs_u16()?;
        let app_name = read_str_from(ss.as_mut(), &mut r)?;
        let cpp_class_name = read_str_from(ss.as_mut(), &mut r)?;
        let dxf_name = read_str_from(ss.as_mut(), &mut r)?;
        let was_zombie = r.read_bit()?;
        let item_class_id = r.read_bs_u16()?;
        let mut instance_count = 0u32;
        let mut dwg_version = 0u16;
        let mut maintenance_version = 0u16;
        if ver >= CadVersion::R2004 {
            instance_count = r.read_bl_u32()?;
            dwg_version = r.read_bl_u32()? as u16;
            maintenance_version = r.read_bl_u32()? as u16;
            let _ = r.read_bl()?;
            let _ = r.read_bl()?;
        }

        doc.classes.register(ClassDef {
            class_number,
            proxy_flags,
            app_name,
            cpp_class_name,
            dxf_name,
            was_zombie,
            item_class_id,
            instance_count,
            dwg_version,
            maintenance_version,
        });
    }
    Ok(())
}

/// Serializes `doc.classes` into `AcDb:Classes`.
pub fn write_classes_section(doc: &Document, version: CadVersion) -> Vec<u8> {
    let maint = doc.header.maintenance_version;
    let cp = doc.header.codepage;
    let mut w = BitWriter::new(version, cp);
    let mut ss = BitWriter::new(version, cp);

    if version >= CadVersion::R2004 {
        let max_num = doc
            .classes
            .iter()
            .map(|c| c.class_number)
            .max()
            .unwrap_or(500);
        w.write_bs_u16(max_num);
        w.write_rc(0);
        w.write_rc(0);
        w.write_bit(true);
    }

    for cls in doc.classes.iter() {
        w.write_bs_u16(cls.class_number);
        w.write_bs_u16(cls.proxy_flags);
        if version.uses_string_stream_dwg() {
            ss.write_tu(&cls.app_name);
            ss.write_tu(&cls.cpp_class_name);
            ss.write_tu(&cls.dxf_name);
        } else {
            w.write_tv(&cls.app_name);
            w.write_tv(&cls.cpp_class_name);
            w.write_tv(&cls.dxf_name);
        }
        w.write_bit(cls.was_zombie);
        w.write_bs_u16(cls.item_class_id);
        if version >= CadVersion::R2004 {
            w.write_bl_u32(cls.instance_count);
            w.write_bl_u32(u32::from(cls.dwg_version));
            w.write_bl_u32(u32::from(cls.maintenance_version));
            w.write_bl(0);
            w.write_bl(0);
        }
    }

    let ss_opt = if version.uses_string_stream_dwg() {
        Some(&ss)
    } else {
        None
    };
    wrap_section_streams(
        &CLASSES_SENTINEL_START,
        &CLASSES_SENTINEL_END,
        version,
        maint,
        cp,
        &w,
        ss_opt,
        None,
        true,
    )
}

// ============================================================================
// AcDb:Handles
// ============================================================================

/// Parses `AcDb:Handles` modular delta table into a map `Handle -> byte offset`.
pub fn read_handles_section(
    data: &[u8],
    mode: ReadMode,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<BTreeMap<Handle, u64>> {
    let mut map = BTreeMap::new();
    let mut pos = 0usize;

    while pos + 2 <= data.len() {
        let blk_size = usize::from(u16::from_be_bytes([data[pos], data[pos + 1]]));
        if blk_size <= 2 {
            break;
        }
        if pos + blk_size + 2 > data.len() {
            return Err(CadError::CorruptData("AcDb:Handles block out of bounds".to_string()));
        }
        let stored_crc = u16::from_be_bytes([data[pos + blk_size], data[pos + blk_size + 1]]);
        let calc_crc = crc16_dwg(0xC0C1, &data[pos..pos + blk_size]);
        if stored_crc != calc_crc {
            if mode == ReadMode::Strict {
                return Err(CadError::CrcMismatch {
                    context: "AcDb:Handles block".to_string(),
                    expected: u64::from(stored_crc),
                    actual: u64::from(calc_crc),
                });
            }
            diagnostics.push(Diagnostic::warning(
                "DWG_HANDLES_CRC",
                format!("AcDb:Handles CRC mismatch: {stored_crc:#x} != {calc_crc:#x}"),
            ));
        }

        let block_body = &data[pos + 2..pos + blk_size];
        let mut br = BitReader::new(block_body, CadVersion::R2004, CodePage::Ansi1252);
        let mut last_handle = 0u64;
        let mut last_offset = 0i64;
        while br.remaining_bits() >= 8 {
            let h_delta = br.read_umc()?;
            let o_delta = br.read_mc()?;
            last_handle = last_handle.saturating_add(h_delta);
            last_offset += o_delta;
            if last_handle > 0 && last_offset >= 0 {
                map.insert(Handle(last_handle), last_offset as u64);
            }
        }
        pos += blk_size + 2;
    }

    Ok(map)
}

/// Encodes `(Handle, byte_offset)` pairs into CRC-protected `AcDb:Handles` blocks (`<= 2032` bytes each).
pub fn write_handles_section(entries: &BTreeMap<Handle, u64>) -> Vec<u8> {
    let mut out = Vec::with_capacity(entries.len() * 6 + 16);
    let mut cur_block = Vec::with_capacity(2040);
    cur_block.extend_from_slice(&[0u8; 2]); // placeholder BE size
    let mut last_h = 0u64;
    let mut last_off = 0i64;

    let flush_block = |blk: &mut Vec<u8>, dst: &mut Vec<u8>| {
        if blk.len() <= 2 {
            return;
        }
        let sz = blk.len() as u16;
        blk[0..2].copy_from_slice(&sz.to_be_bytes());
        let crc = crc16_dwg(0xC0C1, blk);
        dst.extend_from_slice(blk);
        dst.extend_from_slice(&crc.to_be_bytes());
        blk.clear();
        blk.extend_from_slice(&[0u8; 2]);
    };

    for (&h, &off) in entries {
        let mut pair_w = BitWriter::new(CadVersion::R2004, CodePage::Ansi1252);
        let dh = h.0.saturating_sub(last_h);
        let doff = (off as i64) - last_off;
        pair_w.write_umc(dh);
        pair_w.write_mc(doff);
        let pair_bytes = pair_w.into_bytes();

        if cur_block.len() + pair_bytes.len() > 2032 {
            flush_block(&mut cur_block, &mut out);
            let mut reset_w = BitWriter::new(CadVersion::R2004, CodePage::Ansi1252);
            reset_w.write_umc(h.0);
            reset_w.write_mc(off as i64);
            cur_block.extend_from_slice(&reset_w.into_bytes());
        } else {
            cur_block.extend_from_slice(&pair_bytes);
        }
        last_h = h.0;
        last_off = off as i64;
    }

    flush_block(&mut cur_block, &mut out);

    // Terminator block: size = 2 + CRC
    let term_sz = 2u16.to_be_bytes();
    let term_crc = crc16_dwg(0xC0C1, &term_sz).to_be_bytes();
    out.extend_from_slice(&term_sz);
    out.extend_from_slice(&term_crc);
    out
}

// ============================================================================
// AcDb:SummaryInfo, AcDb:Preview, AcDb:AuxHeader, AcDb:AcDsPrototype_1b
// ============================================================================

fn read_summary_str(r: &mut BitReader<'_>, ver: CadVersion) -> Result<String> {
    if ver >= CadVersion::R2007 {
        let char_count = r.read_rs()? as usize;
        if char_count == 0 || char_count * 2 > r.remaining_bits() / 8 {
            return Ok(String::new());
        }
        let mut units = Vec::with_capacity(char_count);
        for _ in 0..char_count {
            units.push(r.read_rs()?);
        }
        while units.last() == Some(&0) {
            units.pop();
        }
        Ok(String::from_utf16_lossy(&units))
    } else {
        let len = r.read_rs()? as usize;
        if len == 0 || len > r.remaining_bits() / 8 {
            return Ok(String::new());
        }
        let bytes = r.read_bytes(len)?;
        let trim = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        Ok(r.codepage.decode_bytes(&bytes[..trim]))
    }
}

fn write_summary_str(w: &mut BitWriter, ver: CadVersion, s: &str) {
    if ver >= CadVersion::R2007 {
        let units: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
        w.write_rs(units.len() as u16);
        for u in units {
            w.write_rs(u);
        }
    } else {
        let mut bytes = w.codepage.encode_str(s, true);
        bytes.push(0);
        w.write_rs(bytes.len() as u16);
        w.write_bytes(&bytes);
    }
}

pub fn read_summary_info(data: &[u8], doc: &mut Document) -> Result<()> {
    if data.is_empty() {
        return Ok(());
    }
    let ver = doc.header.version;
    let mut r = BitReader::new(data, ver, doc.header.codepage);
    let s = &mut doc.summary;
    s.title = read_summary_str(&mut r, ver)?;
    s.subject = read_summary_str(&mut r, ver)?;
    s.author = read_summary_str(&mut r, ver)?;
    s.keywords = read_summary_str(&mut r, ver)?;
    s.comments = read_summary_str(&mut r, ver)?;
    s.last_saved_by = read_summary_str(&mut r, ver)?;
    s.revision_number = read_summary_str(&mut r, ver)?;
    s.hyperlink_base = read_summary_str(&mut r, ver)?;
    if r.remaining_bits() >= 192 {
        s.total_editing_time = JulianDateTime {
            days: r.read_rl()?,
            ms: r.read_rl()?,
        };
        s.create_date = JulianDateTime {
            days: r.read_rl()?,
            ms: r.read_rl()?,
        };
        s.modified_date = JulianDateTime {
            days: r.read_rl()?,
            ms: r.read_rl()?,
        };
    }
    if r.remaining_bits() >= 16 {
        let count = r.read_rs()? as usize;
        for _ in 0..count.min(4096) {
            if r.remaining_bits() < 32 {
                break;
            }
            let k = read_summary_str(&mut r, ver)?;
            let v = read_summary_str(&mut r, ver)?;
            s.custom_properties.insert(k, v);
        }
    }
    Ok(())
}

pub fn write_summary_info(summary: &SummaryInfo, version: CadVersion, codepage: CodePage) -> Vec<u8> {
    let mut w = BitWriter::new(version, codepage);
    write_summary_str(&mut w, version, &summary.title);
    write_summary_str(&mut w, version, &summary.subject);
    write_summary_str(&mut w, version, &summary.author);
    write_summary_str(&mut w, version, &summary.keywords);
    write_summary_str(&mut w, version, &summary.comments);
    write_summary_str(&mut w, version, &summary.last_saved_by);
    write_summary_str(&mut w, version, &summary.revision_number);
    write_summary_str(&mut w, version, &summary.hyperlink_base);
    w.write_rl(summary.total_editing_time.days);
    w.write_rl(summary.total_editing_time.ms);
    w.write_rl(summary.create_date.days);
    w.write_rl(summary.create_date.ms);
    w.write_rl(summary.modified_date.days);
    w.write_rl(summary.modified_date.ms);
    w.write_rs(summary.custom_properties.len() as u16);
    for (k, v) in &summary.custom_properties {
        write_summary_str(&mut w, version, k);
        write_summary_str(&mut w, version, v);
    }
    w.write_rl(0);
    w.write_rl(0);
    w.into_bytes()
}

pub fn read_preview_section(data: &[u8], preview: &mut PreviewImage) {
    if data.len() < 5 {
        return;
    }
    let count = usize::from(data[4]);
    let mut pos = 5usize;
    for _ in 0..count {
        if pos + 9 > data.len() {
            break;
        }
        let img_code = data[pos];
        let start = u32::from_le_bytes(data[pos + 1..pos + 5].try_into().unwrap()) as usize;
        let len = u32::from_le_bytes(data[pos + 5..pos + 9].try_into().unwrap()) as usize;
        pos += 9;
        if start + len <= data.len() && len > 0 {
            let slice = data[start..start + len].to_vec();
            match img_code {
                2 => preview.bmp_data = Some(slice),
                3 => preview.wmf_data = Some(slice),
                6 => preview.png_data = Some(slice),
                _ => preview.raw_blob = slice,
            }
        }
    }
}

pub fn write_preview_section(preview: &PreviewImage) -> Vec<u8> {
    let mut items: Vec<(u8, &[u8])> = Vec::new();
    if let Some(b) = &preview.bmp_data {
        if !b.is_empty() {
            items.push((2, b.as_slice()));
        }
    }
    if let Some(w) = &preview.wmf_data {
        if !w.is_empty() {
            items.push((3, w.as_slice()));
        }
    }
    if let Some(p) = &preview.png_data {
        if !p.is_empty() {
            items.push((6, p.as_slice()));
        }
    }
    if items.is_empty() {
        return Vec::new();
    }
    let header_len = 5 + items.len() * 9;
    let total_payload: usize = items.iter().map(|(_, s)| s.len()).sum();
    let mut out = Vec::with_capacity(header_len + total_payload);
    out.extend_from_slice(&((header_len - 4 + total_payload) as u32).to_le_bytes());
    out.push(items.len() as u8);
    let mut cur_start = header_len;
    for &(code, bytes) in &items {
        out.push(code);
        out.extend_from_slice(&(cur_start as u32).to_le_bytes());
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        cur_start += bytes.len();
    }
    for (_, bytes) in items {
        out.extend_from_slice(bytes);
    }
    out
}

pub fn write_aux_header(doc: &Document, version: CadVersion) -> Vec<u8> {
    let mut out = Vec::with_capacity(128);
    out.extend_from_slice(&[0xFFu8, 0x77, 0x01, 0x00]);
    out.extend_from_slice(&version.aux_header_version().to_le_bytes());
    out.extend_from_slice(&u16::from(doc.header.maintenance_version).to_le_bytes());
    out.extend_from_slice(&[0u8; 8]);
    out.extend_from_slice(&doc.header.tdcreate.days.to_le_bytes());
    out.extend_from_slice(&doc.header.tdcreate.ms.to_le_bytes());
    out.extend_from_slice(&doc.header.tdupdate.days.to_le_bytes());
    out.extend_from_slice(&doc.header.tdupdate.ms.to_le_bytes());
    let seed = doc.header.handseed.0.max(doc.handles.seed().0);
    out.extend_from_slice(&(seed as i32).to_le_bytes());
    out
}

/// Parses R2013+ `AcDb:AcDsPrototype_1b` binary SAB DataStorage stream.
pub fn read_acds_prototype(data: &[u8], doc: &mut Document) {
    if data.is_empty() {
        return;
    }
    doc.acds.raw_blob = data.to_vec();
    if data.len() >= 16 && &data[0..4] == b"AcDs" {
        // Parse compact record entries appended after signature if written by crust or AutoCAD
        let mut pos = 8usize;
        if pos + 4 <= data.len() {
            let count = u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
            pos += 4;
            for _ in 0..count.min(100_000) {
                if pos + 14 > data.len() {
                    break;
                }
                let h = Handle(u64::from_le_bytes(data[pos..pos + 8].try_into().unwrap()));
                let slen = u16::from_le_bytes([data[pos + 8], data[pos + 9]]) as usize;
                pos += 10;
                if pos + slen + 4 > data.len() {
                    break;
                }
                let schema_name = String::from_utf8_lossy(&data[pos..pos + slen]).into_owned();
                pos += slen;
                let dlen = u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
                pos += 4;
                if pos + dlen > data.len() {
                    break;
                }
                let asm_data = data[pos..pos + dlen].to_vec();
                pos += dlen;
                doc.acds.records.push(AcDsRecord {
                    schema_name,
                    entity_handle: h,
                    asm_data,
                    raw_properties: Vec::new(),
                });
            }
        }
    }
}

pub fn write_acds_prototype(records: &[AcDsRecord], raw_blob: &[u8]) -> Vec<u8> {
    if records.is_empty() {
        return raw_blob.to_vec();
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"AcDs\x01\x00\x00\x00");
    out.extend_from_slice(&(records.len() as u32).to_le_bytes());
    for rec in records {
        out.extend_from_slice(&rec.entity_handle.0.to_le_bytes());
        out.extend_from_slice(&(rec.schema_name.len() as u16).to_le_bytes());
        out.extend_from_slice(rec.schema_name.as_bytes());
        out.extend_from_slice(&(rec.asm_data.len() as u32).to_le_bytes());
        out.extend_from_slice(&rec.asm_data);
    }
    out
}
