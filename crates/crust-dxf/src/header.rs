//! DXF `HEADER` section reader and writer.

use crate::tokenizer::{DxfEmitter, DxfToken, TokenValue};
use crust_core::codepage::CodePage;
use crust_core::error::{Diagnostic, ReadMode, Result};
use crust_core::handle::Handle;
use crust_core::header::{Header, HeaderValue, JulianDateTime};
use crust_core::math::{Point2, Point3, Vec3};
use crust_core::style::{Color, LineWeight, PlotStyleMode};
use crust_core::version::CadVersion;
use crust_core::Document;

/// Reads tokens inside `SECTION / HEADER` (from first token after `2 HEADER` up to `0 ENDSEC`).
pub fn read_header(
    tokens: &[DxfToken],
    doc: &mut Document,
    mode: ReadMode,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<()> {
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = &tokens[i];
        if tok.code != 9 {
            i += 1;
            continue;
        }
        let Some(var_name) = tok.value.as_str() else {
            i += 1;
            continue;
        };
        let upper = var_name.to_ascii_uppercase();
        i += 1;
        let start = i;
        while i < tokens.len() && tokens[i].code != 9 {
            i += 1;
        }
        let args = &tokens[start..i];
        apply_header_var(&upper, args, &mut doc.header, mode, diagnostics)?;
    }
    Ok(())
}

fn first_str(args: &[DxfToken], code: i32) -> Option<String> {
    args.iter()
        .find(|t| t.code == code)
        .map(|t| t.value.clone().into_string())
}

fn first_f64(args: &[DxfToken], code: i32) -> Option<f64> {
    args.iter()
        .find(|t| t.code == code)
        .and_then(|t| t.value.as_f64())
}

fn first_i16(args: &[DxfToken], code: i32) -> Option<i16> {
    args.iter()
        .find(|t| t.code == code)
        .and_then(|t| t.value.as_i32())
        .map(|v| v as i16)
}

fn first_bool(args: &[DxfToken], code: i32) -> Option<bool> {
    args.iter()
        .find(|t| t.code == code)
        .and_then(|t| t.value.as_bool())
}

fn first_pt2(args: &[DxfToken]) -> Option<Point2> {
    let x = first_f64(args, 10)?;
    let y = first_f64(args, 20).unwrap_or(0.0);
    Some(Point2::new(x, y))
}

fn first_pt3(args: &[DxfToken]) -> Option<Point3> {
    let x = first_f64(args, 10)?;
    let y = first_f64(args, 20).unwrap_or(0.0);
    let z = first_f64(args, 30).unwrap_or(0.0);
    Some(Point3::new(x, y, z))
}

fn first_vec3(args: &[DxfToken]) -> Option<Vec3> {
    first_pt3(args).map(|p| p.to_vec3())
}

fn apply_header_var(
    var: &str,
    args: &[DxfToken],
    h: &mut Header,
    mode: ReadMode,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<()> {
    match var {
        "$ACADVER" => {
            if let Some(s) = first_str(args, 1) {
                match CadVersion::from_code(&s) {
                    Some(v) => h.version = v,
                    None => {
                        let msg = format!("unknown $ACADVER '{s}'");
                        if mode == ReadMode::Strict {
                            return Err(crust_core::CadError::UnsupportedVersion(msg));
                        }
                        diagnostics.push(Diagnostic::warning("DXF_UNKNOWN_VERSION", msg));
                    }
                }
            }
        }
        "$ACADMAINTVER" => {
            if let Some(v) = first_i16(args, 70) {
                h.maintenance_version = v as u8;
            }
        }
        "$DWGCODEPAGE" => {
            if let Some(s) = first_str(args, 3) {
                h.codepage = CodePage::from_dxf_name(&s);
            }
        }
        "$REQUIREDVERSIONS" => {
            if let Some(tok) = args.iter().find(|t| t.code == 160) {
                if let Some(v) = tok.value.as_i64() {
                    h.required_versions = v as u64;
                }
            }
        }
        "$HANDSEED" => {
            if let Some(s) = first_str(args, 5) {
                if let Some(handle) = Handle::from_hex(&s) {
                    h.handseed = handle;
                }
            }
        }
        "$INSBASE" => {
            if let Some(p) = first_pt3(args) {
                h.insbase = p;
            }
        }
        "$EXTMIN" => {
            if let Some(p) = first_pt3(args) {
                h.extmin = p;
            }
        }
        "$EXTMAX" => {
            if let Some(p) = first_pt3(args) {
                h.extmax = p;
            }
        }
        "$LIMMIN" => {
            if let Some(p) = first_pt2(args) {
                h.limmin = p;
            }
        }
        "$LIMMAX" => {
            if let Some(p) = first_pt2(args) {
                h.limmax = p;
            }
        }
        "$PINSBASE" => {
            if let Some(p) = first_pt3(args) {
                h.pinsbase = p;
            }
        }
        "$PEXTMIN" => {
            if let Some(p) = first_pt3(args) {
                h.pextmin = p;
            }
        }
        "$PEXTMAX" => {
            if let Some(p) = first_pt3(args) {
                h.pextmax = p;
            }
        }
        "$PLIMMIN" => {
            if let Some(p) = first_pt2(args) {
                h.plimmin = p;
            }
        }
        "$PLIMMAX" => {
            if let Some(p) = first_pt2(args) {
                h.plimmax = p;
            }
        }
        "$UCSORG" => {
            if let Some(p) = first_pt3(args) {
                h.ucsorg = p;
            }
        }
        "$UCSXDIR" => {
            if let Some(v) = first_vec3(args) {
                h.ucsxdir = v;
            }
        }
        "$UCSYDIR" => {
            if let Some(v) = first_vec3(args) {
                h.ucsydir = v;
            }
        }
        "$UCSNAME" => {
            if let Some(s) = first_str(args, 2) {
                h.ucsname = s;
            }
        }
        "$UCSORTHOVIEW" => {
            if let Some(v) = first_i16(args, 70) {
                h.ucs_ortho_view = v;
            }
        }
        "$PUCSORG" => {
            if let Some(p) = first_pt3(args) {
                h.pucsorg = p;
            }
        }
        "$PUCSXDIR" => {
            if let Some(v) = first_vec3(args) {
                h.pucsxdir = v;
            }
        }
        "$PUCSYDIR" => {
            if let Some(v) = first_vec3(args) {
                h.pucsydir = v;
            }
        }
        "$PUCSNAME" => {
            if let Some(s) = first_str(args, 2) {
                h.pucsname = s;
            }
        }
        "$PUCSORTHOVIEW" => {
            if let Some(v) = first_i16(args, 70) {
                h.pucs_ortho_view = v;
            }
        }
        "$ORTHOMODE" => if let Some(b) = first_bool(args, 70) { h.orthomode = b; },
        "$REGENMODE" => if let Some(b) = first_bool(args, 70) { h.regenmode = b; },
        "$FILLMODE" => if let Some(b) = first_bool(args, 70) { h.fillmode = b; },
        "$QTEXTMODE" => if let Some(b) = first_bool(args, 70) { h.qtextmode = b; },
        "$MIRRTEXT" => if let Some(b) = first_bool(args, 70) { h.mirrtext = b; },
        "$WORLDVIEW" => if let Some(b) = first_bool(args, 70) { h.worldview = b; },
        "$TILEMODE" => if let Some(b) = first_bool(args, 70) { h.tilemode = b; },
        "$VISRETAIN" => if let Some(b) = first_bool(args, 70) { h.visretain = b; },
        "$DISPSILH" => if let Some(b) = first_bool(args, 70) { h.dispsilh = b; },
        "$PLINEGEN" => if let Some(b) = first_bool(args, 70) { h.plinegen = b; },
        "$PSLTSCALE" => if let Some(b) = first_bool(args, 70) { h.psltscale = b; },
        "$LIMCHECK" => if let Some(b) = first_bool(args, 70) { h.limcheck = b; },
        "$BLIPMODE" => if let Some(b) = first_bool(args, 70) { h.blipmode = b; },
        "$USRTIMER" => if let Some(b) = first_bool(args, 70) { h.usrtimer = b; },
        "$SKPOLY" => if let Some(b) = first_bool(args, 70) { h.skpoly = b; },
        "$ANGDIR" => if let Some(b) = first_bool(args, 70) { h.angdir = b; },
        "$SPLFRAME" => if let Some(b) = first_bool(args, 70) { h.splframe = b; },
        "$ATTREQ" => if let Some(b) = first_bool(args, 70) { h.attreq = b; },
        "$ATTDIA" => if let Some(b) = first_bool(args, 70) { h.attdia = b; },
        "$PLIMCHECK" => if let Some(b) = first_bool(args, 70) { h.plimcheck = b; },
        "$XEDIT" => if let Some(b) = first_bool(args, 290) { h.xedit = b; },
        "$EXTNAMES" => if let Some(b) = first_bool(args, 290) { h.extnames = b; },
        "$OLESTARTUP" => if let Some(b) = first_bool(args, 290) { h.olestartup = b; },

        "$LTSCALE" => if let Some(v) = first_f64(args, 40) { h.ltscale = v; },
        "$CELTSCALE" => if let Some(v) = first_f64(args, 40) { h.celtscale = v; },
        "$TEXTSIZE" => if let Some(v) = first_f64(args, 40) { h.textsize = v; },
        "$TRACEWID" => if let Some(v) = first_f64(args, 40) { h.tracewid = v; },
        "$SKETCHINC" => if let Some(v) = first_f64(args, 40) { h.sketchinc = v; },
        "$FILLETRAD" => if let Some(v) = first_f64(args, 40) { h.filletrad = v; },
        "$THICKNESS" => if let Some(v) = first_f64(args, 40) { h.thickness = v; },
        "$PSVPSCALE" => if let Some(v) = first_f64(args, 40) { h.ps_vp_scale = v; },
        "$ANGBASE" => if let Some(v) = first_f64(args, 50) { h.angbase = v.to_radians(); },
        "$PDSIZE" => if let Some(v) = first_f64(args, 40) { h.pdsize = v; },
        "$PLINEWID" => if let Some(v) = first_f64(args, 40) { h.plinewid = v; },
        "$ELEVATION" => if let Some(v) = first_f64(args, 40) { h.elevation = v; },
        "$PELEVATION" => if let Some(v) = first_f64(args, 40) { h.pelevation = v; },
        "$CHAMFERA" => if let Some(v) = first_f64(args, 40) { h.chamfer_a = v; },
        "$CHAMFERB" => if let Some(v) = first_f64(args, 40) { h.chamfer_b = v; },
        "$CHAMFERC" => if let Some(v) = first_f64(args, 40) { h.chamfer_c = v; },
        "$CHAMFERD" => if let Some(v) = first_f64(args, 40) { h.chamfer_d = v; },
        "$FACETRES" => if let Some(v) = first_f64(args, 40) { h.facetres = v; },
        "$CMLSCALE" => if let Some(v) = first_f64(args, 40) { h.cml_scale = v; },
        "$LATITUDE" => if let Some(v) = first_f64(args, 40) { h.latitude = v; },
        "$LONGITUDE" => if let Some(v) = first_f64(args, 40) { h.longitude = v; },
        "$NORTHDIRECTION" => if let Some(v) = first_f64(args, 40) { h.north_direction = v; },
        "$SHADOWPLANELOCATION" => if let Some(v) = first_f64(args, 40) { h.shadow_plane_location = v; },

        "$LUNITS" => if let Some(v) = first_i16(args, 70) { h.lunits = v; },
        "$LUPREC" => if let Some(v) = first_i16(args, 70) { h.luprec = v; },
        "$AUNITS" => if let Some(v) = first_i16(args, 70) { h.aunits = v; },
        "$AUPREC" => if let Some(v) = first_i16(args, 70) { h.auprec = v; },
        "$OSMODE" => if let Some(v) = first_i16(args, 70) { h.osmode = v; },
        "$ATTMODE" => if let Some(v) = first_i16(args, 70) { h.attmode = v; },
        "$COORDS" => if let Some(v) = first_i16(args, 70) { h.coords = v; },
        "$PDMODE" => if let Some(v) = first_i16(args, 70) { h.pdmode = v; },
        "$PICKSTYLE" => if let Some(v) = first_i16(args, 70) { h.pickstyle = v; },
        "$SPLINETYPE" => if let Some(v) = first_i16(args, 70) { h.splinetype = v; },
        "$SPLINESEGS" => if let Some(v) = first_i16(args, 70) { h.splinesegs = v; },
        "$SURFU" => if let Some(v) = first_i16(args, 70) { h.surfu = v; },
        "$SURFV" => if let Some(v) = first_i16(args, 70) { h.surfv = v; },
        "$SURFTYPE" => if let Some(v) = first_i16(args, 70) { h.surftype = v; },
        "$SURFTAB1" => if let Some(v) = first_i16(args, 70) { h.surftab1 = v; },
        "$SURFTAB2" => if let Some(v) = first_i16(args, 70) { h.surftab2 = v; },
        "$SHADEDGE" => if let Some(v) = first_i16(args, 70) { h.shadedge = v; },
        "$SHADEDIF" => if let Some(v) = first_i16(args, 70) { h.shadedif = v; },
        "$UNITMODE" => if let Some(v) = first_i16(args, 70) { h.unitmode = v; },
        "$MAXACTVP" => if let Some(v) = first_i16(args, 70) { h.maxactvp = v; },
        "$ISOLINES" => if let Some(v) = first_i16(args, 70) { h.isolines = v; },
        "$CMLJUST" => if let Some(v) = first_i16(args, 70) { h.cml_justify = v; },
        "$TREEDEPTH" => if let Some(v) = first_i16(args, 70) { h.treedepth = v; },
        "$MEASUREMENT" => if let Some(v) = first_i16(args, 70) { h.measurement = v; },
        "$INSUNITS" => if let Some(v) = first_i16(args, 70) { h.insunits = v; },
        "$PROXYGRAPHICS" => if let Some(v) = first_i16(args, 70) { h.proxygraphics = v; },
        "$SORTENTS" => if let Some(v) = first_i16(args, 280) { h.sortents = v as u8; },
        "$INDEXCTL" => if let Some(v) = first_i16(args, 280) { h.indexctl = v as u8; },
        "$TIMEZONE" => if let Some(v) = first_i16(args, 70) { h.time_zone = i32::from(v); },

        "$CECOLOR" => if let Some(v) = first_i16(args, 62) { h.cecolor = Color::from_dxf_aci(v); },
        "$CELWEIGHT" => if let Some(v) = first_i16(args, 370) { h.celweight = LineWeight::from_dxf_i16(v); },
        "$CEPSNTYPE" => if let Some(v) = first_i16(args, 380) { h.cepsntype = PlotStyleMode::from_u8(v as u8); },
        "$CLAYER" => if let Some(s) = first_str(args, 8) { h.clayer_name = s; },
        "$CELTYPE" => if let Some(s) = first_str(args, 6) { h.celtype_name = s; },
        "$TEXTSTYLE" => if let Some(s) = first_str(args, 7) { h.textstyle_name = s; },
        "$DIMSTYLE" => if let Some(s) = first_str(args, 2) { h.dimstyle_name = s; },
        "$CMLSTYLE" => if let Some(s) = first_str(args, 2) { h.cmlstyle_name = s; },
        "$MENU" => if let Some(s) = first_str(args, 1) { h.menu = s; },
        "$FINGERPRINTGUID" => if let Some(s) = first_str(args, 2) { h.fingerprint_guid = s; },
        "$VERSIONGUID" => if let Some(s) = first_str(args, 2) { h.version_guid = s; },
        "$HYPERLINKBASE" => if let Some(s) = first_str(args, 1) { h.hyperlink_base = s; },
        "$STYLESHEET" => if let Some(s) = first_str(args, 1) { h.stylesheet = s; },
        "$PROJECTNAME" => if let Some(s) = first_str(args, 1) { h.project_name = s; },

        "$TDCREATE" => if let Some(v) = first_f64(args, 40) { h.tdcreate = JulianDateTime::from_f64(v); },
        "$TDUPDATE" => if let Some(v) = first_f64(args, 40) { h.tdupdate = JulianDateTime::from_f64(v); },
        "$TDUCREATE" => if let Some(v) = first_f64(args, 40) { h.tducreate = JulianDateTime::from_f64(v); },
        "$TDUUPDATE" => if let Some(v) = first_f64(args, 40) { h.tduupdate = JulianDateTime::from_f64(v); },
        "$TDINDWG" => if let Some(v) = first_f64(args, 40) { h.tdindwg = JulianDateTime::from_f64(v); },
        "$TDUSRTIMER" => if let Some(v) = first_f64(args, 40) { h.tdusrtimer = JulianDateTime::from_f64(v); },

        // Dimension variables
        "$DIMASO" => if let Some(b) = first_bool(args, 70) { h.dimaso = b; },
        "$DIMSHO" => if let Some(b) = first_bool(args, 70) { h.dimsho = b; },
        "$DIMPOST" => if let Some(s) = first_str(args, 1) { h.dim.dimpost = s; },
        "$DIMAPOST" => if let Some(s) = first_str(args, 1) { h.dim.dimapost = s; },
        "$DIMBLK" => if let Some(s) = first_str(args, 1) { h.dim.dimblk = s; },
        "$DIMBLK1" => if let Some(s) = first_str(args, 1) { h.dim.dimblk1 = s; },
        "$DIMBLK2" => if let Some(s) = first_str(args, 1) { h.dim.dimblk2 = s; },
        "$DIMLDRBLK" => if let Some(s) = first_str(args, 1) { h.dim.dimldrblk_name = s; },
        "$DIMTXSTY" => if let Some(s) = first_str(args, 7) { h.dim.dimtxsty_name = s; },
        "$DIMSCALE" => if let Some(v) = first_f64(args, 40) { h.dim.dimscale = v; },
        "$DIMASZ" => if let Some(v) = first_f64(args, 40) { h.dim.dimasz = v; },
        "$DIMEXO" => if let Some(v) = first_f64(args, 40) { h.dim.dimexo = v; },
        "$DIMDLI" => if let Some(v) = first_f64(args, 40) { h.dim.dimdli = v; },
        "$DIMEXE" => if let Some(v) = first_f64(args, 40) { h.dim.dimexe = v; },
        "$DIMRND" => if let Some(v) = first_f64(args, 40) { h.dim.dimrnd = v; },
        "$DIMDLE" => if let Some(v) = first_f64(args, 40) { h.dim.dimdle = v; },
        "$DIMTP" => if let Some(v) = first_f64(args, 40) { h.dim.dimtp = v; },
        "$DIMTM" => if let Some(v) = first_f64(args, 40) { h.dim.dimtm = v; },
        "$DIMTXT" => if let Some(v) = first_f64(args, 40) { h.dim.dimtxt = v; },
        "$DIMCEN" => if let Some(v) = first_f64(args, 40) { h.dim.dimcen = v; },
        "$DIMTSZ" => if let Some(v) = first_f64(args, 40) { h.dim.dimtsz = v; },
        "$DIMALTF" => if let Some(v) = first_f64(args, 40) { h.dim.dimaltf = v; },
        "$DIMLFAC" => if let Some(v) = first_f64(args, 40) { h.dim.dimlfac = v; },
        "$DIMTVP" => if let Some(v) = first_f64(args, 40) { h.dim.dimtvp = v; },
        "$DIMTFAC" => if let Some(v) = first_f64(args, 40) { h.dim.dimtfac = v; },
        "$DIMGAP" => if let Some(v) = first_f64(args, 40) { h.dim.dimgap = v; },
        "$DIMALTD" => if let Some(v) = first_i16(args, 70) { h.dim.dimaltd = v; },
        "$DIMTOL" => if let Some(b) = first_bool(args, 70) { h.dim.dimtol = b; },
        "$DIMLIM" => if let Some(b) = first_bool(args, 70) { h.dim.dimlim = b; },
        "$DIMTIH" => if let Some(b) = first_bool(args, 70) { h.dim.dimtih = b; },
        "$DIMTOH" => if let Some(b) = first_bool(args, 70) { h.dim.dimtoh = b; },
        "$DIMSE1" => if let Some(b) = first_bool(args, 70) { h.dim.dimse1 = b; },
        "$DIMSE2" => if let Some(b) = first_bool(args, 70) { h.dim.dimse2 = b; },
        "$DIMTAD" => if let Some(v) = first_i16(args, 70) { h.dim.dimtad = v; },
        "$DIMZIN" => if let Some(v) = first_i16(args, 70) { h.dim.dimzin = v; },
        "$DIMAZIN" => if let Some(v) = first_i16(args, 70) { h.dim.dimazin = v; },
        "$DIMALT" => if let Some(b) = first_bool(args, 70) { h.dim.dimalt = b; },
        "$DIMALTU" => if let Some(v) = first_i16(args, 70) { h.dim.dimaltu = v; },
        "$DIMALTTD" => if let Some(v) = first_i16(args, 70) { h.dim.dimalttd = v; },
        "$DIMALTTZ" => if let Some(v) = first_i16(args, 70) { h.dim.dimalttz = v; },
        "$DIMUPT" => if let Some(b) = first_bool(args, 70) { h.dim.dimupt = b; },
        "$DIMATFIT" => if let Some(v) = first_i16(args, 70) { h.dim.dimatfit = v; },
        "$DIMCLRD" => if let Some(v) = first_i16(args, 70) { h.dim.dimclrd = Color::from_dxf_aci(v); },
        "$DIMCLRE" => if let Some(v) = first_i16(args, 70) { h.dim.dimclre = Color::from_dxf_aci(v); },
        "$DIMCLRT" => if let Some(v) = first_i16(args, 70) { h.dim.dimclrt = Color::from_dxf_aci(v); },
        "$DIMADEC" => if let Some(v) = first_i16(args, 70) { h.dim.dimadec = v; },
        "$DIMDEC" => if let Some(v) = first_i16(args, 70) { h.dim.dimdec = v; },
        "$DIMTDEC" => if let Some(v) = first_i16(args, 70) { h.dim.dimtdec = v; },
        "$DIMLUNIT" => if let Some(v) = first_i16(args, 70) { h.dim.dimlunit = v; },
        "$DIMFRAC" => if let Some(v) = first_i16(args, 70) { h.dim.dimfrac = v; },
        "$DIMDSEP" => if let Some(v) = first_i16(args, 70) {
            if let Some(ch) = char::from_u32(v as u32) {
                h.dim.dimdsep = ch;
            }
        },
        "$DIMTMOVE" => if let Some(v) = first_i16(args, 70) { h.dim.dimtmove = v; },
        "$DIMJUST" => if let Some(v) = first_i16(args, 70) { h.dim.dimjust = v; },
        "$DIMSD1" => if let Some(b) = first_bool(args, 70) { h.dim.dimsd1 = b; },
        "$DIMSD2" => if let Some(b) = first_bool(args, 70) { h.dim.dimsd2 = b; },
        "$DIMTOLJ" => if let Some(v) = first_i16(args, 70) { h.dim.dimtolj = v; },
        "$DIMTZIN" => if let Some(v) = first_i16(args, 70) { h.dim.dimtzin = v; },
        "$DIMALTZ" => if let Some(v) = first_i16(args, 70) { h.dim.dimaltz = v; },
        "$DIMTOFL" => if let Some(b) = first_bool(args, 70) { h.dim.dimtofl = b; },
        "$DIMSOXD" => if let Some(b) = first_bool(args, 70) { h.dim.dimsoxd = b; },
        "$DIMSAH" => if let Some(b) = first_bool(args, 70) { h.dim.dimsah = b; },
        "$DIMTIX" => if let Some(b) = first_bool(args, 70) { h.dim.dimtix = b; },
        "$DIMAUNIT" => if let Some(v) = first_i16(args, 70) { h.dim.dimaunit = v; },
        "$DIMLWD" => if let Some(v) = first_i16(args, 70) { h.dim.dimlwd = LineWeight::from_dxf_i16(v); },
        "$DIMLWE" => if let Some(v) = first_i16(args, 70) { h.dim.dimlwe = LineWeight::from_dxf_i16(v); },
        "$DIMARCSYM" => if let Some(v) = first_i16(args, 70) { h.dim.dimarcsym = v; },
        "$DIMFXLON" => if let Some(b) = first_bool(args, 70) { h.dim.dimfxlon = b; },
        "$DIMFXL" => if let Some(v) = first_f64(args, 40) { h.dim.dimfxl = v; },
        "$DIMJOGANG" => if let Some(v) = first_f64(args, 40) { h.dim.dimjogang = v.to_radians(); },
        "$DIMTFILL" => if let Some(v) = first_i16(args, 70) { h.dim.dimtfill = v; },
        "$DIMTFILLCLR" => if let Some(v) = first_i16(args, 70) { h.dim.dimtfillclr = Color::from_dxf_aci(v); },
        "$DIMTXTDIRECTION" => if let Some(b) = first_bool(args, 70) { h.dim.dimtxtdirection = b; },
        _ => {
            if let Some(val) = args_to_header_value(args) {
                h.custom_vars.insert(var.to_string(), val);
            }
        }
    }
    Ok(())
}

fn args_to_header_value(args: &[DxfToken]) -> Option<HeaderValue> {
    if first_f64(args, 30).is_some() && first_f64(args, 10).is_some() {
        return first_pt3(args).map(HeaderValue::Point3);
    }
    if first_f64(args, 20).is_some() && first_f64(args, 10).is_some() {
        return first_pt2(args).map(HeaderValue::Point2);
    }
    let first = args.first()?;
    Some(match &first.value {
        TokenValue::String(s) => HeaderValue::String(s.clone()),
        TokenValue::Int16(v) => HeaderValue::Int16(*v),
        TokenValue::Int32(v) => HeaderValue::Int32(*v),
        TokenValue::Int64(v) => HeaderValue::Int64(*v),
        TokenValue::Real(v) => HeaderValue::Real(*v),
        TokenValue::Bool(b) => HeaderValue::Bool(*b),
        TokenValue::Binary(_) => HeaderValue::String(first.value.clone().into_string()),
    })
}

/// Emits the complete `SECTION / HEADER` block tailored to `doc.version()`.
pub fn write_header(em: &mut DxfEmitter, doc: &Document) {
    let h = &doc.header;
    let ver = h.version;

    em.str(0, "SECTION");
    em.str(2, "HEADER");

    em.str(9, "$ACADVER");
    em.str(1, ver.as_code());

    if ver.is_r2004_or_later() {
        em.str(9, "$ACADMAINTVER");
        em.i16(70, i16::from(h.maintenance_version));
    }

    em.str(9, "$DWGCODEPAGE");
    em.str(3, h.codepage.to_dxf_name());

    if ver >= CadVersion::R2013 {
        em.str(9, "$REQUIREDVERSIONS");
        em.i64(160, h.required_versions as i64);
    }

    let seed = Handle(h.handseed.0.max(doc.handles.seed().0));
    if !ver.requires_dxf_r13_structure() {
        em.str(9, "$HANDLING");
        em.i16(70, 1);
    }
    em.str(9, "$HANDSEED");
    em.handle(5, seed);

    let var_pt3 = |em: &mut DxfEmitter, name: &str, p: Point3| {
        em.str(9, name);
        em.pt3(10, p);
    };
    let var_pt2 = |em: &mut DxfEmitter, name: &str, p: Point2| {
        em.str(9, name);
        em.pt2(10, p);
    };
    let var_i16 = |em: &mut DxfEmitter, name: &str, code: i32, v: i16| {
        em.str(9, name);
        em.i16(code, v);
    };
    let var_f64 = |em: &mut DxfEmitter, name: &str, code: i32, v: f64| {
        em.str(9, name);
        em.f64(code, v);
    };
    let var_str = |em: &mut DxfEmitter, name: &str, code: i32, s: &str| {
        em.str(9, name);
        em.str(code, s);
    };

    var_pt3(em, "$INSBASE", h.insbase);
    var_pt3(em, "$EXTMIN", h.extmin);
    var_pt3(em, "$EXTMAX", h.extmax);
    var_pt2(em, "$LIMMIN", h.limmin);
    var_pt2(em, "$LIMMAX", h.limmax);
    var_i16(em, "$ORTHOMODE", 70, i16::from(h.orthomode));
    var_i16(em, "$REGENMODE", 70, i16::from(h.regenmode));
    var_i16(em, "$FILLMODE", 70, i16::from(h.fillmode));
    var_i16(em, "$QTEXTMODE", 70, i16::from(h.qtextmode));
    var_i16(em, "$MIRRTEXT", 70, i16::from(h.mirrtext));
    if !ver.requires_dxf_r13_structure() {
        var_i16(em, "$DRAGMODE", 70, h.dragmode);
    }
    var_f64(em, "$LTSCALE", 40, h.ltscale);
    var_i16(em, "$OSMODE", 70, h.osmode);
    var_i16(em, "$ATTMODE", 70, h.attmode);
    var_f64(em, "$TEXTSIZE", 40, h.textsize);
    var_f64(em, "$TRACEWID", 40, h.tracewid);
    var_str(em, "$TEXTSTYLE", 7, &h.textstyle_name);
    var_str(em, "$CLAYER", 8, &h.clayer_name);
    var_str(em, "$CELTYPE", 6, &h.celtype_name);
    var_i16(em, "$CECOLOR", 62, h.cecolor.to_dxf_aci());
    if ver.requires_dxf_r13_structure() {
        var_f64(em, "$CELTSCALE", 40, h.celtscale);
        var_i16(em, "$DISPSILH", 70, i16::from(h.dispsilh));
    }
    var_f64(em, "$CHAMFERA", 40, h.chamfer_a);
    var_f64(em, "$CHAMFERB", 40, h.chamfer_b);
    if ver.requires_dxf_r13_structure() {
        var_f64(em, "$CHAMFERC", 40, h.chamfer_c);
        var_f64(em, "$CHAMFERD", 40, h.chamfer_d);
    }
    var_f64(em, "$FACETRES", 40, h.facetres);
    var_i16(em, "$ISOLINES", 70, h.isolines);
    var_i16(em, "$LUNITS", 70, h.lunits);
    var_i16(em, "$LUPREC", 70, h.luprec);
    var_f64(em, "$SKETCHINC", 40, h.sketchinc);
    var_f64(em, "$FILLETRAD", 40, h.filletrad);
    var_i16(em, "$AUNITS", 70, h.aunits);
    var_i16(em, "$AUPREC", 70, h.auprec);
    var_str(em, "$MENU", 1, &h.menu);
    var_f64(em, "$ELEVATION", 40, h.elevation);
    var_f64(em, "$PELEVATION", 40, h.pelevation);
    var_f64(em, "$THICKNESS", 40, h.thickness);
    var_i16(em, "$LIMCHECK", 70, i16::from(h.limcheck));
    var_f64(em, "$TDCREATE", 40, h.tdcreate.to_f64());
    var_f64(em, "$TDUPDATE", 40, h.tdupdate.to_f64());
    if ver >= CadVersion::R2000 {
        var_f64(em, "$TDUCREATE", 40, h.tducreate.to_f64());
        var_f64(em, "$TDUUPDATE", 40, h.tduupdate.to_f64());
    }
    var_f64(em, "$TDINDWG", 40, h.tdindwg.to_f64());
    var_f64(em, "$TDUSRTIMER", 40, h.tdusrtimer.to_f64());
    var_i16(em, "$USRTIMER", 70, i16::from(h.usrtimer));
    var_f64(em, "$ANGBASE", 50, h.angbase.to_degrees());
    var_i16(em, "$ANGDIR", 70, i16::from(h.angdir));
    var_i16(em, "$PDMODE", 70, h.pdmode);
    var_f64(em, "$PDSIZE", 40, h.pdsize);
    var_f64(em, "$PLINEWID", 40, h.plinewid);
    var_i16(em, "$SPLFRAME", 70, i16::from(h.splframe));
    var_i16(em, "$SPLINETYPE", 70, h.splinetype);
    var_i16(em, "$SPLINESEGS", 70, h.splinesegs);
    var_i16(em, "$SURFTAB1", 70, h.surftab1);
    var_i16(em, "$SURFTAB2", 70, h.surftab2);
    var_i16(em, "$SURFTYPE", 70, h.surftype);
    var_i16(em, "$SURFU", 70, h.surfu);
    var_i16(em, "$SURFV", 70, h.surfv);
    var_i16(em, "$WORLDVIEW", 70, i16::from(h.worldview));
    var_i16(em, "$TILEMODE", 70, i16::from(h.tilemode));
    var_i16(em, "$PLIMCHECK", 70, i16::from(h.plimcheck));
    var_pt3(em, "$PINSBASE", h.pinsbase);
    var_pt3(em, "$PEXTMIN", h.pextmin);
    var_pt3(em, "$PEXTMAX", h.pextmax);
    var_pt2(em, "$PLIMMIN", h.plimmin);
    var_pt2(em, "$PLIMMAX", h.plimmax);
    var_i16(em, "$UNITMODE", 70, h.unitmode);
    var_i16(em, "$MAXACTVP", 70, h.maxactvp);
    var_i16(em, "$PLINEGEN", 70, i16::from(h.plinegen));
    var_i16(em, "$PSLTSCALE", 70, i16::from(h.psltscale));
    var_i16(em, "$TREEDEPTH", 70, h.treedepth);
    var_str(em, "$UCSNAME", 2, &h.ucsname);
    var_pt3(em, "$UCSORG", h.ucsorg);
    var_pt3(em, "$UCSXDIR", h.ucsxdir.to_point3());
    var_pt3(em, "$UCSYDIR", h.ucsydir.to_point3());
    var_str(em, "$PUCSNAME", 2, &h.pucsname);
    var_pt3(em, "$PUCSORG", h.pucsorg);
    var_pt3(em, "$PUCSXDIR", h.pucsxdir.to_point3());
    var_pt3(em, "$PUCSYDIR", h.pucsydir.to_point3());
    var_i16(em, "$VISRETAIN", 70, i16::from(h.visretain));

    if ver >= CadVersion::R2000 {
        var_i16(em, "$MEASUREMENT", 70, h.measurement);
        var_i16(em, "$INSUNITS", 70, h.insunits);
        var_i16(em, "$CELWEIGHT", 370, h.celweight.to_dxf_i16());
        var_i16(em, "$CEPSNTYPE", 380, h.cepsntype as i16);
        em.str(9, "$EXTNAMES");
        em.bool(290, h.extnames);
        em.str(9, "$XEDIT");
        em.bool(290, h.xedit);
        var_i16(em, "$PROXYGRAPHICS", 70, h.proxygraphics);
        var_i16(em, "$SORTENTS", 280, i16::from(h.sortents));
        var_i16(em, "$INDEXCTL", 280, i16::from(h.indexctl));
        var_str(em, "$HYPERLINKBASE", 1, &h.hyperlink_base);
        var_str(em, "$STYLESHEET", 1, &h.stylesheet);
        var_str(em, "$FINGERPRINTGUID", 2, &h.fingerprint_guid);
        var_str(em, "$VERSIONGUID", 2, &h.version_guid);
    }

    // Core dimension settings
    let d = &h.dim;
    var_f64(em, "$DIMSCALE", 40, d.dimscale);
    var_f64(em, "$DIMASZ", 40, d.dimasz);
    var_f64(em, "$DIMEXO", 40, d.dimexo);
    var_f64(em, "$DIMDLI", 40, d.dimdli);
    var_f64(em, "$DIMRND", 40, d.dimrnd);
    var_f64(em, "$DIMDLE", 40, d.dimdle);
    var_f64(em, "$DIMEXE", 40, d.dimexe);
    var_f64(em, "$DIMTP", 40, d.dimtp);
    var_f64(em, "$DIMTM", 40, d.dimtm);
    var_f64(em, "$DIMTXT", 40, d.dimtxt);
    var_f64(em, "$DIMCEN", 40, d.dimcen);
    var_f64(em, "$DIMTSZ", 40, d.dimtsz);
    var_i16(em, "$DIMTOL", 70, i16::from(d.dimtol));
    var_i16(em, "$DIMLIM", 70, i16::from(d.dimlim));
    var_i16(em, "$DIMTIH", 70, i16::from(d.dimtih));
    var_i16(em, "$DIMTOH", 70, i16::from(d.dimtoh));
    var_i16(em, "$DIMSE1", 70, i16::from(d.dimse1));
    var_i16(em, "$DIMSE2", 70, i16::from(d.dimse2));
    var_i16(em, "$DIMTAD", 70, d.dimtad);
    var_i16(em, "$DIMZIN", 70, d.dimzin);
    var_str(em, "$DIMBLK", 1, &d.dimblk);
    var_i16(em, "$DIMASO", 70, i16::from(h.dimaso));
    var_i16(em, "$DIMSHO", 70, i16::from(h.dimsho));
    var_str(em, "$DIMPOST", 1, &d.dimpost);
    var_str(em, "$DIMAPOST", 1, &d.dimapost);
    var_i16(em, "$DIMALT", 70, i16::from(d.dimalt));
    var_i16(em, "$DIMALTD", 70, d.dimaltd);
    var_f64(em, "$DIMALTF", 40, d.dimaltf);
    var_f64(em, "$DIMLFAC", 40, d.dimlfac);
    var_i16(em, "$DIMTOFL", 70, i16::from(d.dimtofl));
    var_f64(em, "$DIMTVP", 40, d.dimtvp);
    var_i16(em, "$DIMTIX", 70, i16::from(d.dimtix));
    var_i16(em, "$DIMSOXD", 70, i16::from(d.dimsoxd));
    var_i16(em, "$DIMSAH", 70, i16::from(d.dimsah));
    var_str(em, "$DIMBLK1", 1, &d.dimblk1);
    var_str(em, "$DIMBLK2", 1, &d.dimblk2);
    var_str(em, "$DIMSTYLE", 2, &h.dimstyle_name);
    var_i16(em, "$DIMCLRD", 70, d.dimclrd.to_dxf_aci());
    var_i16(em, "$DIMCLRE", 70, d.dimclre.to_dxf_aci());
    var_i16(em, "$DIMCLRT", 70, d.dimclrt.to_dxf_aci());
    var_f64(em, "$DIMTFAC", 40, d.dimtfac);
    var_f64(em, "$DIMGAP", 40, d.dimgap);

    if ver.requires_dxf_r13_structure() {
        var_i16(em, "$DIMJUST", 70, d.dimjust);
        var_i16(em, "$DIMSD1", 70, i16::from(d.dimsd1));
        var_i16(em, "$DIMSD2", 70, i16::from(d.dimsd2));
        var_i16(em, "$DIMTOLJ", 70, d.dimtolj);
        var_i16(em, "$DIMTZIN", 70, d.dimtzin);
        var_i16(em, "$DIMALTZ", 70, d.dimaltz);
        var_i16(em, "$DIMALTTZ", 70, d.dimalttz);
        var_i16(em, "$DIMUPT", 70, i16::from(d.dimupt));
        var_str(em, "$DIMTXSTY", 7, &d.dimtxsty_name);
        var_i16(em, "$DIMUNIT", 70, d.dimlunit);
        var_i16(em, "$DIMDEC", 70, d.dimdec);
        var_i16(em, "$DIMTDEC", 70, d.dimtdec);
        var_i16(em, "$DIMALTU", 70, d.dimaltu);
        var_i16(em, "$DIMALTTD", 70, d.dimalttd);
        var_i16(em, "$DIMAUNIT", 70, d.dimaunit);
    }
    if ver >= CadVersion::R2000 {
        var_i16(em, "$DIMADEC", 70, d.dimadec);
        var_i16(em, "$DIMAZIN", 70, d.dimazin);
        var_i16(em, "$DIMATFIT", 70, d.dimatfit);
        var_i16(em, "$DIMFRAC", 70, d.dimfrac);
        var_i16(em, "$DIMLUNIT", 70, d.dimlunit);
        var_i16(em, "$DIMDSEP", 70, d.dimdsep as i16);
        var_i16(em, "$DIMTMOVE", 70, d.dimtmove);
        var_str(em, "$DIMLDRBLK", 1, &d.dimldrblk_name);
        var_i16(em, "$DIMLWD", 70, d.dimlwd.to_dxf_i16());
        var_i16(em, "$DIMLWE", 70, d.dimlwe.to_dxf_i16());
    }
    if ver >= CadVersion::R2007 {
        var_i16(em, "$DIMARCSYM", 70, d.dimarcsym);
        var_i16(em, "$DIMFXLON", 70, i16::from(d.dimfxlon));
        var_f64(em, "$DIMFXL", 40, d.dimfxl);
        var_f64(em, "$DIMJOGANG", 40, d.dimjogang.to_degrees());
        var_i16(em, "$DIMTFILL", 70, d.dimtfill);
        var_i16(em, "$DIMTFILLCLR", 70, d.dimtfillclr.to_dxf_aci());
        var_i16(em, "$DIMTXTDIRECTION", 70, i16::from(d.dimtxtdirection));
    }

    // Preserve unknown custom header variables
    for (name, val) in &h.custom_vars {
        em.str(9, name);
        match val {
            HeaderValue::String(s) => em.str(1, s),
            HeaderValue::Int16(v) => em.i16(70, *v),
            HeaderValue::Int32(v) => em.i32(90, *v),
            HeaderValue::Int64(v) => em.i64(160, *v),
            HeaderValue::Real(v) => em.f64(40, *v),
            HeaderValue::Point2(p) => em.pt2(10, *p),
            HeaderValue::Point3(p) => em.pt3(10, *p),
            HeaderValue::Bool(b) => em.bool(290, *b),
            HeaderValue::Handle(hh) => em.handle(5, *hh),
        }
    }

    em.str(0, "ENDSEC");
}
