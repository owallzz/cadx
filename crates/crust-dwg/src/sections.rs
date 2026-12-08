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

#[inline]
fn has_extra_rl_in_header_or_classes(ver: CadVersion, maint: u8) -> bool {
    ver >= CadVersion::R2018 || ((ver == CadVersion::R2010 || ver == CadVersion::R2013) && maint > 3)
}

/// Parses an R2007+ string stream attached to a sized section (`Header`, `Classes`).
fn open_section_streams<'a>(
    payload: &'a [u8],
    version: CadVersion,
    codepage: CodePage,
    maint: u8,
) -> Result<(BitReader<'a>, Option<BitReader<'a>>)> {
    let mut off = 4usize;
    if has_extra_rl_in_header_or_classes(version, maint) {
        if payload.len() < 8 {
            return Err(CadError::CorruptData("section truncated before extra RL".to_string()));
        }
        off = 8;
    }
    let slice = &payload[off..];
    if !version.uses_string_stream_dwg() {
        return Ok((BitReader::new(slice, version, codepage), None));
    }
    let mut r = BitReader::new(slice, version, codepage);
    let bit_size = r.read_rl()? as usize;
    let total_bits = bit_size.min(slice.len() * 8);
    let main = BitReader::with_bit_limit(slice, total_bits, version, codepage);
    let mut main_positioned = main.clone();
    main_positioned.set_bit_pos(32)?; // right after `RL bit_size`

    let mut strings = None;
    if total_bits >= 33 {
        let mut sr = BitReader::new(slice, version, codepage);
        sr.set_bit_pos(total_bits - 1)?;
        if sr.read_bit()? && total_bits >= 17 {
            sr.set_bit_pos(total_bits - 17)?;
            let lo = sr.read_rs()?;
            let (sz_pos, str_bits) = if (lo & 0x8000) != 0 && total_bits >= 33 {
                sr.set_bit_pos(total_bits - 33)?;
                let hi = sr.read_rs()?;
                (total_bits - 33, usize::from(lo & 0x7FFF) | (usize::from(hi) << 15))
            } else {
                (total_bits - 17, usize::from(lo))
            };
            if str_bits <= sz_pos {
                let mut str_r = BitReader::with_bit_limit(slice, sz_pos, version, codepage);
                str_r.set_bit_pos(sz_pos - str_bits)?;
                strings = Some(str_r);
            }
        }
    }
    Ok((main_positioned, strings))
}

fn wrap_section_streams(
    version: CadVersion,
    maint: u8,
    codepage: CodePage,
    main: &BitWriter,
    strings: Option<&BitWriter>,
) -> Vec<u8> {
    let mut body = BitWriter::new(version, codepage);
    if version.uses_string_stream_dwg() {
        // Placeholder for `RL size_in_bits`
        let placeholder_pos = body.bit_pos();
        body.write_rl(0);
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

        let total_bits = body.bit_pos() as u32;
        let _ = placeholder_pos;
        let mut raw = body.into_bytes();
        raw[0..4].copy_from_slice(&total_bits.to_le_bytes());

        let mut out = Vec::with_capacity(8 + raw.len() + 2);
        out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        if has_extra_rl_in_header_or_classes(version, maint) {
            out.extend_from_slice(&0u32.to_le_bytes());
        }
        out.extend_from_slice(&raw);
        let crc = crc16_dwg(0xC0C1, &out[4..]);
        out.extend_from_slice(&crc.to_le_bytes());
        out
    } else {
        let raw = main.clone().into_bytes();
        let mut out = Vec::with_capacity(8 + raw.len() + 2);
        out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        if has_extra_rl_in_header_or_classes(version, maint) {
            out.extend_from_slice(&0u32.to_le_bytes());
        }
        out.extend_from_slice(&raw);
        let crc = crc16_dwg(0xC0C1, &raw);
        out.extend_from_slice(&crc.to_le_bytes());
        out
    }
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

    let (mut r, mut ss) = open_section_streams(payload, ver, cp, maint)?;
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

    let h = &mut doc.header;
    h.dimaso = r.read_bit()?;
    h.dimsho = r.read_bit()?;
    h.plinegen = r.read_bit()?;
    h.orthomode = r.read_bit()?;
    h.regenmode = r.read_bit()?;
    h.fillmode = r.read_bit()?;
    h.qtextmode = r.read_bit()?;
    h.psltscale = r.read_bit()?;
    h.limcheck = r.read_bit()?;
    h.blipmode = r.read_bit()?;
    h.usrtimer = r.read_bit()?;
    h.skpoly = r.read_bit()?;
    h.angdir = r.read_bit()?;
    h.splframe = r.read_bit()?;
    h.mirrtext = r.read_bit()?;
    h.worldview = r.read_bit()?;
    h.tilemode = r.read_bit()?;
    h.plimcheck = r.read_bit()?;
    h.visretain = r.read_bit()?;
    h.dispsilh = r.read_bit()?;
    h.attreq = r.read_bit()?;
    h.attdia = r.read_bit()?;
    h.xedit = r.read_bit()?;
    h.extnames = r.read_bit()?;

    h.proxygraphics = r.read_bs()?;
    h.treedepth = r.read_bs()?;
    h.lunits = r.read_bs()?;
    h.luprec = r.read_bs()?;
    h.aunits = r.read_bs()?;
    h.auprec = r.read_bs()?;
    h.attmode = r.read_bs()?;
    h.pdmode = r.read_bs()?;
    h.osmode = r.read_bs()?;
    h.coords = r.read_bs()?;
    h.pickstyle = r.read_bs()?;
    h.splinetype = r.read_bs()?;
    h.splinesegs = r.read_bs()?;
    h.surfu = r.read_bs()?;
    h.surfv = r.read_bs()?;
    h.surftype = r.read_bs()?;
    h.surftab1 = r.read_bs()?;
    h.surftab2 = r.read_bs()?;
    h.shadedge = r.read_bs()?;
    h.shadedif = r.read_bs()?;
    h.unitmode = r.read_bs()?;
    h.maxactvp = r.read_bs()?;
    h.isolines = r.read_bs()?;
    h.cml_justify = r.read_bs()?;
    h.textqlty = r.read_bs()?;
    h.measurement = r.read_bs()?;
    h.insunits = r.read_bs()?;
    h.dragmode = r.read_bs()?;
    h.obscolor = r.read_bs()?;
    h.obsltype = r.read_bs()?;

    h.ltscale = r.read_bd()?;
    h.textsize = r.read_bd()?;
    h.tracewid = r.read_bd()?;
    h.sketchinc = r.read_bd()?;
    h.filletrad = r.read_bd()?;
    h.thickness = r.read_bd()?;
    h.angbase = r.read_bd()?;
    h.pdsize = r.read_bd()?;
    h.plinewid = r.read_bd()?;
    h.ps_vp_scale = r.read_bd()?;
    h.elevation = r.read_bd()?;
    h.pelevation = r.read_bd()?;
    h.chamfer_a = r.read_bd()?;
    h.chamfer_b = r.read_bd()?;
    h.chamfer_c = r.read_bd()?;
    h.chamfer_d = r.read_bd()?;
    h.facetres = r.read_bd()?;
    h.celtscale = r.read_bd()?;
    h.cml_scale = r.read_bd()?;

    h.tdcreate = JulianDateTime {
        days: r.read_bl_u32()?,
        ms: r.read_bl_u32()?,
    };
    h.tdupdate = JulianDateTime {
        days: r.read_bl_u32()?,
        ms: r.read_bl_u32()?,
    };
    h.tducreate = JulianDateTime {
        days: r.read_bl_u32()?,
        ms: r.read_bl_u32()?,
    };
    h.tduupdate = JulianDateTime {
        days: r.read_bl_u32()?,
        ms: r.read_bl_u32()?,
    };
    h.tdindwg = JulianDateTime {
        days: r.read_bl_u32()?,
        ms: r.read_bl_u32()?,
    };
    h.tdusrtimer = JulianDateTime {
        days: r.read_bl_u32()?,
        ms: r.read_bl_u32()?,
    };

    h.insbase = r.read_3bd()?;
    h.extmin = r.read_3bd()?;
    h.extmax = r.read_3bd()?;
    h.limmin = r.read_2rd()?;
    h.limmax = r.read_2rd()?;
    h.ucsorg = r.read_3bd()?;
    h.ucsxdir = r.read_3bd()?.to_vec3();
    h.ucsydir = r.read_3bd()?.to_vec3();
    h.pinsbase = r.read_3bd()?;
    h.pextmin = r.read_3bd()?;
    h.pextmax = r.read_3bd()?;
    h.plimmin = r.read_2rd()?;
    h.plimmax = r.read_2rd()?;
    h.pucsorg = r.read_3bd()?;
    h.pucsxdir = r.read_3bd()?.to_vec3();
    h.pucsydir = r.read_3bd()?.to_vec3();

    h.cecolor = r.read_cmc(ss.as_mut())?;
    h.celweight = LineWeight::from_dwg_index(r.read_rc()?);
    h.sortents = r.read_rc()?;
    h.indexctl = r.read_rc()?;

    // Strings
    h.menu = read_str_from(ss.as_mut(), &mut r)?;
    h.fingerprint_guid = read_str_from(ss.as_mut(), &mut r)?;
    h.version_guid = read_str_from(ss.as_mut(), &mut r)?;
    h.hyperlink_base = read_str_from(ss.as_mut(), &mut r)?;
    h.stylesheet = read_str_from(ss.as_mut(), &mut r)?;
    h.project_name = read_str_from(ss.as_mut(), &mut r)?;
    h.last_saved_by = read_str_from(ss.as_mut(), &mut r)?;

    // Dimension style header vars
    let d = &mut h.dim;
    d.dimscale = r.read_bd()?;
    d.dimasz = r.read_bd()?;
    d.dimexo = r.read_bd()?;
    d.dimdli = r.read_bd()?;
    d.dimexe = r.read_bd()?;
    d.dimrnd = r.read_bd()?;
    d.dimdle = r.read_bd()?;
    d.dimtp = r.read_bd()?;
    d.dimtm = r.read_bd()?;
    d.dimtxt = r.read_bd()?;
    d.dimcen = r.read_bd()?;
    d.dimtsz = r.read_bd()?;
    d.dimaltf = r.read_bd()?;
    d.dimlfac = r.read_bd()?;
    d.dimtvp = r.read_bd()?;
    d.dimtfac = r.read_bd()?;
    d.dimgap = r.read_bd()?;
    d.dimfxl = r.read_bd()?;
    d.dimjogang = r.read_bd()?;
    d.dimaltd = r.read_bs()?;
    d.dimtol = r.read_bit()?;
    d.dimlim = r.read_bit()?;
    d.dimtih = r.read_bit()?;
    d.dimtoh = r.read_bit()?;
    d.dimse1 = r.read_bit()?;
    d.dimse2 = r.read_bit()?;
    d.dimtad = r.read_bs()?;
    d.dimzin = r.read_bs()?;
    d.dimazin = r.read_bs()?;
    d.dimalt = r.read_bit()?;
    d.dimaltu = r.read_bs()?;
    d.dimalttd = r.read_bs()?;
    d.dimalttz = r.read_bs()?;
    d.dimupt = r.read_bit()?;
    d.dimatfit = r.read_bs()?;
    d.dimfxlon = r.read_bit()?;
    d.dimtxtdirection = r.read_bit()?;
    d.dimadec = r.read_bs()?;
    d.dimdec = r.read_bs()?;
    d.dimtdec = r.read_bs()?;
    d.dimlunit = r.read_bs()?;
    d.dimfrac = r.read_bs()?;
    d.dimdsep = char::from_u32(r.read_bs()? as u32).unwrap_or('.');
    d.dimtmove = r.read_bs()?;
    d.dimjust = r.read_bs()?;
    d.dimsd1 = r.read_bit()?;
    d.dimsd2 = r.read_bit()?;
    d.dimtolj = r.read_bs()?;
    d.dimtzin = r.read_bs()?;
    d.dimaltz = r.read_bs()?;
    d.dimtofl = r.read_bit()?;
    d.dimsoxd = r.read_bit()?;
    d.dimsah = r.read_bit()?;
    d.dimtix = r.read_bit()?;
    d.dimaunit = r.read_bs()?;
    d.dimarcsym = r.read_bs()?;
    d.dimtfill = r.read_bs()?;
    d.dimclrd = r.read_cmc(ss.as_mut())?;
    d.dimclre = r.read_cmc(ss.as_mut())?;
    d.dimclrt = r.read_cmc(ss.as_mut())?;
    d.dimtfillclr = r.read_cmc(ss.as_mut())?;
    d.dimlwd = LineWeight::from_dwg_index(r.read_rc()?);
    d.dimlwe = LineWeight::from_dwg_index(r.read_rc()?);
    d.dimpost = read_str_from(ss.as_mut(), &mut r)?;
    d.dimapost = read_str_from(ss.as_mut(), &mut r)?;

    // Database handles ($HANDSEED in main stream + control/current handles)
    let (_, handseed) = r.read_handle(Handle::NULL)?;
    h.handseed = handseed;
    doc.handles.set_seed(handseed);

    let (_, clayer) = r.read_handle(Handle::NULL)?;
    let (_, celtype) = r.read_handle(Handle::NULL)?;
    let (_, textstyle) = r.read_handle(Handle::NULL)?;
    let (_, dimstyle) = r.read_handle(Handle::NULL)?;
    let (_, cmlstyle) = r.read_handle(Handle::NULL)?;
    let (_, cepsnid) = r.read_handle(Handle::NULL)?;
    let (_, ucs_h) = r.read_handle(Handle::NULL)?;
    let (_, pucs_h) = r.read_handle(Handle::NULL)?;
    let (_, dim_txsty) = r.read_handle(Handle::NULL)?;
    let (_, nod) = r.read_handle(Handle::NULL)?;
    let (_, blk_ctrl) = r.read_handle(Handle::NULL)?;
    let (_, lay_ctrl) = r.read_handle(Handle::NULL)?;
    let (_, sty_ctrl) = r.read_handle(Handle::NULL)?;
    let (_, ltp_ctrl) = r.read_handle(Handle::NULL)?;
    let (_, vw_ctrl) = r.read_handle(Handle::NULL)?;
    let (_, ucs_ctrl) = r.read_handle(Handle::NULL)?;
    let (_, vp_ctrl) = r.read_handle(Handle::NULL)?;
    let (_, app_ctrl) = r.read_handle(Handle::NULL)?;
    let (_, dim_ctrl) = r.read_handle(Handle::NULL)?;

    h.clayer_handle = clayer;
    h.celtype_handle = celtype;
    h.textstyle_handle = textstyle;
    h.dimstyle_handle = dimstyle;
    h.cmlstyle_handle = cmlstyle;
    h.cepsnid_handle = cepsnid;
    h.ucs_handle = ucs_h;
    h.pucs_handle = pucs_h;
    h.dim.dimtxsty_handle = dim_txsty;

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

    w.write_bit(h.dimaso);
    w.write_bit(h.dimsho);
    w.write_bit(h.plinegen);
    w.write_bit(h.orthomode);
    w.write_bit(h.regenmode);
    w.write_bit(h.fillmode);
    w.write_bit(h.qtextmode);
    w.write_bit(h.psltscale);
    w.write_bit(h.limcheck);
    w.write_bit(h.blipmode);
    w.write_bit(h.usrtimer);
    w.write_bit(h.skpoly);
    w.write_bit(h.angdir);
    w.write_bit(h.splframe);
    w.write_bit(h.mirrtext);
    w.write_bit(h.worldview);
    w.write_bit(h.tilemode);
    w.write_bit(h.plimcheck);
    w.write_bit(h.visretain);
    w.write_bit(h.dispsilh);
    w.write_bit(h.attreq);
    w.write_bit(h.attdia);
    w.write_bit(h.xedit);
    w.write_bit(h.extnames);

    w.write_bs(h.proxygraphics);
    w.write_bs(h.treedepth);
    w.write_bs(h.lunits);
    w.write_bs(h.luprec);
    w.write_bs(h.aunits);
    w.write_bs(h.auprec);
    w.write_bs(h.attmode);
    w.write_bs(h.pdmode);
    w.write_bs(h.osmode);
    w.write_bs(h.coords);
    w.write_bs(h.pickstyle);
    w.write_bs(h.splinetype);
    w.write_bs(h.splinesegs);
    w.write_bs(h.surfu);
    w.write_bs(h.surfv);
    w.write_bs(h.surftype);
    w.write_bs(h.surftab1);
    w.write_bs(h.surftab2);
    w.write_bs(h.shadedge);
    w.write_bs(h.shadedif);
    w.write_bs(h.unitmode);
    w.write_bs(h.maxactvp);
    w.write_bs(h.isolines);
    w.write_bs(h.cml_justify);
    w.write_bs(h.textqlty);
    w.write_bs(h.measurement);
    w.write_bs(h.insunits);
    w.write_bs(h.dragmode);
    w.write_bs(h.obscolor);
    w.write_bs(h.obsltype);

    w.write_bd(h.ltscale);
    w.write_bd(h.textsize);
    w.write_bd(h.tracewid);
    w.write_bd(h.sketchinc);
    w.write_bd(h.filletrad);
    w.write_bd(h.thickness);
    w.write_bd(h.angbase);
    w.write_bd(h.pdsize);
    w.write_bd(h.plinewid);
    w.write_bd(h.ps_vp_scale);
    w.write_bd(h.elevation);
    w.write_bd(h.pelevation);
    w.write_bd(h.chamfer_a);
    w.write_bd(h.chamfer_b);
    w.write_bd(h.chamfer_c);
    w.write_bd(h.chamfer_d);
    w.write_bd(h.facetres);
    w.write_bd(h.celtscale);
    w.write_bd(h.cml_scale);

    w.write_bl_u32(h.tdcreate.days);
    w.write_bl_u32(h.tdcreate.ms);
    w.write_bl_u32(h.tdupdate.days);
    w.write_bl_u32(h.tdupdate.ms);
    w.write_bl_u32(h.tducreate.days);
    w.write_bl_u32(h.tducreate.ms);
    w.write_bl_u32(h.tduupdate.days);
    w.write_bl_u32(h.tduupdate.ms);
    w.write_bl_u32(h.tdindwg.days);
    w.write_bl_u32(h.tdindwg.ms);
    w.write_bl_u32(h.tdusrtimer.days);
    w.write_bl_u32(h.tdusrtimer.ms);

    w.write_3bd(h.insbase);
    w.write_3bd(h.extmin);
    w.write_3bd(h.extmax);
    w.write_2rd(h.limmin);
    w.write_2rd(h.limmax);
    w.write_3bd(h.ucsorg);
    w.write_3bd(h.ucsxdir.to_point3());
    w.write_3bd(h.ucsydir.to_point3());
    w.write_3bd(h.pinsbase);
    w.write_3bd(h.pextmin);
    w.write_3bd(h.pextmax);
    w.write_2rd(h.plimmin);
    w.write_2rd(h.plimmax);
    w.write_3bd(h.pucsorg);
    w.write_3bd(h.pucsxdir.to_point3());
    w.write_3bd(h.pucsydir.to_point3());

    let mut ss_mut = if version.uses_string_stream_dwg() {
        Some(&mut ss)
    } else {
        None
    };
    w.write_cmc(&h.cecolor, ss_mut.as_deref_mut());
    w.write_rc(h.celweight.to_dwg_index());
    w.write_rc(h.sortents);
    w.write_rc(h.indexctl);

    write_str_to(ss_mut.as_deref_mut(), &mut w, &h.menu);
    write_str_to(ss_mut.as_deref_mut(), &mut w, &h.fingerprint_guid);
    write_str_to(ss_mut.as_deref_mut(), &mut w, &h.version_guid);
    write_str_to(ss_mut.as_deref_mut(), &mut w, &h.hyperlink_base);
    write_str_to(ss_mut.as_deref_mut(), &mut w, &h.stylesheet);
    write_str_to(ss_mut.as_deref_mut(), &mut w, &h.project_name);
    write_str_to(ss_mut.as_deref_mut(), &mut w, &h.last_saved_by);

    let d = &h.dim;
    w.write_bd(d.dimscale);
    w.write_bd(d.dimasz);
    w.write_bd(d.dimexo);
    w.write_bd(d.dimdli);
    w.write_bd(d.dimexe);
    w.write_bd(d.dimrnd);
    w.write_bd(d.dimdle);
    w.write_bd(d.dimtp);
    w.write_bd(d.dimtm);
    w.write_bd(d.dimtxt);
    w.write_bd(d.dimcen);
    w.write_bd(d.dimtsz);
    w.write_bd(d.dimaltf);
    w.write_bd(d.dimlfac);
    w.write_bd(d.dimtvp);
    w.write_bd(d.dimtfac);
    w.write_bd(d.dimgap);
    w.write_bd(d.dimfxl);
    w.write_bd(d.dimjogang);
    w.write_bs(d.dimaltd);
    w.write_bit(d.dimtol);
    w.write_bit(d.dimlim);
    w.write_bit(d.dimtih);
    w.write_bit(d.dimtoh);
    w.write_bit(d.dimse1);
    w.write_bit(d.dimse2);
    w.write_bs(d.dimtad);
    w.write_bs(d.dimzin);
    w.write_bs(d.dimazin);
    w.write_bit(d.dimalt);
    w.write_bs(d.dimaltu);
    w.write_bs(d.dimalttd);
    w.write_bs(d.dimalttz);
    w.write_bit(d.dimupt);
    w.write_bs(d.dimatfit);
    w.write_bit(d.dimfxlon);
    w.write_bit(d.dimtxtdirection);
    w.write_bs(d.dimadec);
    w.write_bs(d.dimdec);
    w.write_bs(d.dimtdec);
    w.write_bs(d.dimlunit);
    w.write_bs(d.dimfrac);
    w.write_bs(d.dimdsep as i16);
    w.write_bs(d.dimtmove);
    w.write_bs(d.dimjust);
    w.write_bit(d.dimsd1);
    w.write_bit(d.dimsd2);
    w.write_bs(d.dimtolj);
    w.write_bs(d.dimtzin);
    w.write_bs(d.dimaltz);
    w.write_bit(d.dimtofl);
    w.write_bit(d.dimsoxd);
    w.write_bit(d.dimsah);
    w.write_bit(d.dimtix);
    w.write_bs(d.dimaunit);
    w.write_bs(d.dimarcsym);
    w.write_bs(d.dimtfill);
    w.write_cmc(&d.dimclrd, ss_mut.as_deref_mut());
    w.write_cmc(&d.dimclre, ss_mut.as_deref_mut());
    w.write_cmc(&d.dimclrt, ss_mut.as_deref_mut());
    w.write_cmc(&d.dimtfillclr, ss_mut.as_deref_mut());
    w.write_rc(d.dimlwd.to_dwg_index());
    w.write_rc(d.dimlwe.to_dwg_index());
    write_str_to(ss_mut.as_deref_mut(), &mut w, &d.dimpost);
    write_str_to(ss_mut.as_deref_mut(), &mut w, &d.dimapost);

    let seed = Handle(h.handseed.0.max(doc.handles.seed().0));
    w.write_handle(0, seed);
    w.write_handle(5, h.clayer_handle);
    w.write_handle(5, h.celtype_handle);
    w.write_handle(5, h.textstyle_handle);
    w.write_handle(5, h.dimstyle_handle);
    w.write_handle(5, h.cmlstyle_handle);
    w.write_handle(5, h.cepsnid_handle);
    w.write_handle(5, h.ucs_handle);
    w.write_handle(5, h.pucs_handle);
    w.write_handle(5, h.dim.dimtxsty_handle);
    w.write_handle(3, doc.root_dictionary_handle);
    w.write_handle(3, doc.blocks.handle);
    w.write_handle(3, doc.layers.handle);
    w.write_handle(3, doc.text_styles.handle);
    w.write_handle(3, doc.linetypes.handle);
    w.write_handle(3, doc.views.handle);
    w.write_handle(3, doc.ucs_table.handle);
    w.write_handle(3, doc.vports.handle);
    w.write_handle(3, doc.app_ids.handle);
    w.write_handle(3, doc.dim_styles.handle);

    let _ = ss_mut;
    let ss_opt = if version.uses_string_stream_dwg() {
        Some(&ss)
    } else {
        None
    };
    wrap_section_streams(version, maint, cp, &w, ss_opt)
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

    let (mut r, mut ss) = open_section_streams(payload, ver, cp, maint)?;
    if ver >= CadVersion::R2004 {
        let _max_cls_num = r.read_bs()?;
        let _ = r.read_rc()?;
        let _ = r.read_rc()?;
        let _ = r.read_bit()?;
    }

    while r.remaining_bits() >= 32 {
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
            let _app_ver = r.read_bl_u32()?;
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
            w.write_bl_u32(0);
            w.write_bl_u32(u32::from(cls.dwg_version));
            w.write_bl_u32(u32::from(cls.maintenance_version));
            w.write_bl(0);
            w.write_bl(0);
        }
    }
    // End marker class number 0
    w.write_bs_u16(0);

    let ss_opt = if version.uses_string_stream_dwg() {
        Some(&ss)
    } else {
        None
    };
    wrap_section_streams(version, maint, cp, &w, ss_opt)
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
