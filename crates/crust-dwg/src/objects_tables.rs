//! DWG Symbol Table control objects (`0x30`..=`0x46`) and symbol table records (`0x31`..=`0x47`).

use crate::bitstream::{read_str_from, write_str_to, BitWriter};
use crate::objects_common::{
    read_non_entity_header, write_non_entity_header, ParsedObjectFrame,
};
use crust_core::error::Result;
use crust_core::handle::Handle;
use crust_core::style::LineWeight;
use crust_core::tables::*;
use crust_core::version::CadVersion;
use crust_core::Document;

#[inline]
fn read_xref_dependant_bits(r: &mut crate::bitstream::BitReader<'_>, ver: CadVersion) -> Result<()> {
    if ver >= CadVersion::R2007 {
        let _xref_idx = r.read_bs()?;
    } else {
        let _flags64 = r.read_bit()?;
        let _xref_idx = r.read_bs()?;
        let _xdep = r.read_bit()?;
    }
    Ok(())
}

#[inline]
fn write_xref_dependant_bits(w: &mut BitWriter) {
    if w.version >= CadVersion::R2007 {
        w.write_bs(0);
    } else {
        w.write_bit(false);
        w.write_bs(0);
        w.write_bit(false);
    }
}

/// Reads a symbol table control header (`BLOCK_CONTROL` `0x30`, `LAYER_CONTROL` `0x32`, etc.).
pub fn read_table_control(frame: &mut ParsedObjectFrame<'_>, doc: &mut Document) -> Result<()> {
    let (_owner, _reactors, _xdic) = read_non_entity_header(frame)?;
    let count = frame.main.read_bl_u32()? as usize;
    let ot = frame.obj_type;
    let h = frame.handle;

    match ot {
        0x30 => doc.blocks.handle = h,
        0x32 => doc.layers.handle = h,
        0x34 => doc.text_styles.handle = h,
        0x38 => doc.linetypes.handle = h,
        0x3C => doc.views.handle = h,
        0x3E => doc.ucs_table.handle = h,
        0x40 => doc.vports.handle = h,
        0x42 => doc.app_ids.handle = h,
        0x44 => doc.dim_styles.handle = h,
        _ => {}
    }

    let extra = if matches!(ot, 0x30 | 0x38) { 2 } else { 0 };
    for _ in 0..(count.min(1_000_000) + extra) {
        if frame.handles.remaining_bits() >= 8 {
            let _ = frame.handles.read_handle(h)?;
        }
    }
    Ok(())
}

/// Serializes any symbol table control header into `(main, handles)`.
pub fn write_table_control(
    control_h: Handle,
    owner_h: Handle,
    record_handles: &[Handle],
    excluded_tail_pair: Option<(Handle, Handle)>,
    version: CadVersion,
    cp: crust_core::codepage::CodePage,
) -> (BitWriter, BitWriter) {
    let mut w = BitWriter::new(version, cp);
    let mut hw = BitWriter::new(version, cp);
    write_non_entity_header(owner_h, &[], Handle::NULL, &mut w, &mut hw);
    let mut list_handles: Vec<Handle> = Vec::with_capacity(record_handles.len());
    for &rh in record_handles {
        if let Some((a, b)) = excluded_tail_pair {
            if rh == a || rh == b {
                continue;
            }
        }
        list_handles.push(rh);
    }
    w.write_bl_u32(list_handles.len() as u32);
    for rh in list_handles {
        hw.write_handle(2, rh);
    }
    if let Some((a, b)) = excluded_tail_pair {
        hw.write_handle(3, a);
        hw.write_handle(3, b);
    }
    let _ = control_h;
    (w, hw)
}

/// Reads any table record object (`0x31`, `0x33`, `0x35`, `0x39`, `0x3D`, `0x3F`, `0x41`, `0x43`, `0x45`, `0x47`).
pub fn read_table_record(frame: &mut ParsedObjectFrame<'_>, doc: &mut Document) -> Result<()> {
    let ver = frame.main.version;
    let obj_h = frame.handle;
    let (owner, _reactors, _xdic) = read_non_entity_header(frame)?;
    let ot = frame.obj_type;
    if ot == 0x47 {
        return Ok(());
    }

    let name = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
    read_xref_dependant_bits(&mut frame.main, ver)?;

    match ot {
        0x31 => {
            // BLOCK_HEADER
            let r = &mut frame.main;
            let is_anonymous = r.read_bit()?;
            let has_attributes = r.read_bit()?;
            let blk_is_xref = r.read_bit()?;
            let xref_is_overlaid = r.read_bit()?;
            let is_loaded = if ver >= CadVersion::R2000 {
                r.read_bit()?
            } else {
                true
            };
            let entity_count = if ver >= CadVersion::R2004 && !blk_is_xref && !xref_is_overlaid {
                r.read_bl_u32()? as usize
            } else {
                0
            };
            let base_point = frame.main.read_3bd()?;
            let xref_path = read_str_from(frame.strings.as_mut(), &mut frame.main)?;

            let mut insert_count = 0usize;
            let mut description = String::new();
            let mut preview_icon = Vec::new();
            if ver >= CadVersion::R2000 {
                while frame.main.remaining_bits() >= 8 {
                    if frame.main.read_rc()? == 0 {
                        break;
                    }
                    insert_count += 1;
                }
                description = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
                let preview_sz = frame.main.read_bl_u32()? as usize;
                if preview_sz > 0 && preview_sz <= frame.main.remaining_bits() / 8 {
                    preview_icon = frame.main.read_bytes(preview_sz)?;
                }
            }
            let insert_units = if ver >= CadVersion::R2007 {
                frame.main.read_bs()?
            } else {
                0
            };
            let explodable = if ver >= CadVersion::R2007 {
                frame.main.read_bit()?
            } else {
                true
            };
            let scalability = if ver >= CadVersion::R2007 {
                frame.main.read_rc()?
            } else {
                1
            };

            let hr = &mut frame.handles;
            let _null_h = if hr.remaining_bits() >= 8 { hr.read_handle(obj_h)?.1 } else { Handle::NULL };
            let block_begin_handle = if hr.remaining_bits() >= 8 { hr.read_handle(obj_h)?.1 } else { Handle::NULL };
            if ver <= CadVersion::R2000 && !blk_is_xref && !xref_is_overlaid
                && hr.remaining_bits() >= 16
            {
                let _first_ent = hr.read_handle(obj_h)?;
                let _last_ent = hr.read_handle(obj_h)?;
            }
            let mut entity_handles = Vec::with_capacity(entity_count.min(1_000_000));
            if ver >= CadVersion::R2004 {
                for _ in 0..entity_count {
                    if hr.remaining_bits() >= 8 {
                        entity_handles.push(hr.read_handle(obj_h)?.1);
                    }
                }
            }
            let endblk_handle = if hr.remaining_bits() >= 8 { hr.read_handle(obj_h)?.1 } else { Handle::NULL };
            if ver >= CadVersion::R2000 {
                for _ in 0..insert_count {
                    if hr.remaining_bits() >= 8 {
                        let _ins_h = hr.read_handle(obj_h)?;
                    }
                }
            }
            let layout_handle = if ver >= CadVersion::R2000 && hr.remaining_bits() >= 8 {
                hr.read_handle(obj_h)?.1
            } else {
                Handle::NULL
            };

            let mut fl = 0u16;
            if is_anonymous { fl |= 1; }
            if has_attributes { fl |= 2; }
            if blk_is_xref { fl |= 4; }
            if xref_is_overlaid { fl |= 8; }

            doc.blocks.insert(BlockRecord {
                handle: obj_h,
                owner_handle: owner,
                name,
                flags: fl,
                origin: base_point,
                description,
                xref_path,
                preview_icon,
                insert_units,
                explodable,
                scalability,
                block_begin_handle,
                endblk_handle,
                entity_handles,
                layout_handle,
                is_anonymous,
                has_attributes,
                is_xref: blk_is_xref,
                xref_is_overlaid,
                is_loaded,
                insert_handles: Vec::new(),
                xdata: frame.eed.clone(),
            });
        }
        0x33 => {
            // LAYER
            let (is_frozen, is_on, is_frozen_in_new_vp, is_locked, plottable, lw) =
                if ver <= CadVersion::R14 {
                    let frz = frame.main.read_bit()?;
                    let off = frame.main.read_bit()?;
                    let frz_nvp = frame.main.read_bit()?;
                    let lck = frame.main.read_bit()?;
                    (frz, !off, frz_nvp, lck, true, LineWeight::Default)
                } else {
                    let values = frame.main.read_bs_u16()?;
                    let frz = (values & 1) != 0;
                    let on = (values & 2) == 0;
                    let frz_nvp = (values & 4) != 0;
                    let lck = (values & 8) != 0;
                    let plt = (values & 16) != 0;
                    let lineweight = LineWeight::from_dwg_index(((values >> 5) & 0x1F) as u8);
                    (frz, on, frz_nvp, lck, plt, lineweight)
                };
            let color = frame.main.read_cmc(frame.strings.as_mut())?;
            let hr = &mut frame.handles;
            let _ctrl_h = if hr.remaining_bits() >= 8 { hr.read_handle(obj_h)?.1 } else { Handle::NULL };
            let plotstyle_handle = if ver >= CadVersion::R2000 && hr.remaining_bits() >= 8 {
                hr.read_handle(obj_h)?.1
            } else {
                Handle::NULL
            };
            let material_handle = if ver >= CadVersion::R2007 && hr.remaining_bits() >= 8 {
                hr.read_handle(obj_h)?.1
            } else {
                Handle::NULL
            };
            let linetype_handle = if hr.remaining_bits() >= 8 {
                hr.read_handle(obj_h)?.1
            } else {
                Handle::NULL
            };
            let mut flags = 0u16;
            if is_frozen { flags |= 1; }
            if is_frozen_in_new_vp { flags |= 2; }
            if is_locked { flags |= 4; }

            doc.layers.insert(Layer {
                handle: obj_h,
                owner_handle: owner,
                name,
                flags,
                color,
                is_on,
                is_frozen,
                is_frozen_in_new_vp,
                is_locked,
                plottable,
                lineweight: lw,
                linetype_handle,
                plotstyle_handle,
                material_handle,
                xdata: frame.eed.clone(),
                ..Default::default()
            });
        }
        0x35 => {
            // STYLE
            let r = &mut frame.main;
            let is_shape_file = r.read_bit()?;
            let is_vertical = r.read_bit()?;
            let fixed_height = r.read_bd()?;
            let width_factor = r.read_bd()?;
            let oblique_angle = r.read_bd()?;
            let text_gen_flags = r.read_rc()?;
            let last_height = r.read_bd()?;
            let font_file = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
            let bigfont_file = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
            let mut flags = 0u16;
            if is_shape_file { flags |= 1; }
            if is_vertical { flags |= 4; }
            doc.text_styles.insert(TextStyle {
                handle: obj_h,
                owner_handle: owner,
                name,
                flags,
                is_shape_file,
                is_vertical,
                fixed_height,
                width_factor,
                oblique_angle,
                text_gen_flags,
                last_height,
                font_file,
                bigfont_file,
                xdata: frame.eed.clone(),
                ..Default::default()
            });
        }
        0x39 => {
            // LTYPE
            let description = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
            let pattern_length = frame.main.read_bd()?;
            let alignment = char::from_u32(u32::from(frame.main.read_rc()?)).unwrap_or('A');
            let num_dashes = usize::from(frame.main.read_rc()?);
            let mut dashes = Vec::with_capacity(num_dashes);
            let mut has_text_area = false;
            for _ in 0..num_dashes {
                let length = frame.main.read_bd()?;
                let shape_number = frame.main.read_bs()?;
                let ox = frame.main.read_rd()?;
                let oy = frame.main.read_rd()?;
                let scale = frame.main.read_bd()?;
                let rotation = frame.main.read_bd()?;
                let cf = frame.main.read_bs()?;
                if (cf & 0x02) != 0 {
                    has_text_area = true;
                }
                dashes.push(LinetypeDash {
                    length,
                    shape_number,
                    offset: crust_core::Point2::new(ox, oy),
                    scale,
                    rotation,
                    complex_flags: cf,
                    is_absolute_rotation: (cf & 1) != 0,
                    ..Default::default()
                });
            }
            if ver <= CadVersion::R2004 {
                if frame.main.remaining_bits() >= 256 * 8 {
                    let _ = frame.main.read_bytes(256)?;
                }
            } else if has_text_area && frame.main.remaining_bits() >= 512 * 8 {
                let _ = frame.main.read_bytes(512)?;
            }
            doc.linetypes.insert(Linetype {
                handle: obj_h,
                owner_handle: owner,
                name,
                flags: 0,
                description,
                pattern_length,
                alignment,
                dashes,
                xdata: frame.eed.clone(),
            });
        }
        0x3D => {
            // VIEW
            let r = &mut frame.main;
            let view_height = r.read_bd()?;
            let view_width = r.read_bd()?;
            let view_center = r.read_2rd()?;
            let target = r.read_3bd()?;
            let view_dir = r.read_3bd()?.to_vec3();
            let twist_angle = r.read_bd()?;
            let lens_length = r.read_bd()?;
            let front_clip = r.read_bd()?;
            let back_clip = r.read_bd()?;
            let mut view_mode = 0u16;
            if r.read_bit()? { view_mode |= 1; }
            if r.read_bit()? { view_mode |= 2; }
            if r.read_bit()? { view_mode |= 4; }
            if r.read_bit()? { view_mode |= 16; }
            let render_mode = if ver >= CadVersion::R2000 { r.read_rc()? } else { 0 };
            if ver >= CadVersion::R2007 {
                let _use_def_lights = r.read_bit()?;
                let _def_light_type = r.read_rc()?;
                let _brightness = r.read_bd()?;
                let _contrast = r.read_bd()?;
                let _ambient = frame.main.read_cmc(frame.strings.as_mut())?;
            }
            let is_pspace = frame.main.read_bit()?;
            let has_associated_ucs = if ver >= CadVersion::R2000 { frame.main.read_bit()? } else { false };
            let mut v = View {
                handle: obj_h,
                owner_handle: owner,
                name,
                flags: u16::from(is_pspace),
                view_height,
                view_width,
                view_center,
                view_dir,
                target,
                lens_length,
                front_clip,
                back_clip,
                twist_angle,
                view_mode,
                render_mode,
                is_pspace,
                has_associated_ucs,
                xdata: frame.eed.clone(),
                ..Default::default()
            };
            if has_associated_ucs {
                v.ucs_origin = frame.main.read_3bd()?;
                v.ucs_xdir = frame.main.read_3bd()?.to_vec3();
                v.ucs_ydir = frame.main.read_3bd()?.to_vec3();
                v.ucs_elevation = frame.main.read_bd()?;
                v.ucs_ortho_type = frame.main.read_bs()?;
            }
            doc.views.insert(v);
        }
        0x3F => {
            // UCS
            let r = &mut frame.main;
            let origin = r.read_3bd()?;
            let x_axis = r.read_3bd()?.to_vec3();
            let y_axis = r.read_3bd()?.to_vec3();
            let elevation = if ver >= CadVersion::R2000 { r.read_bd()? } else { 0.0 };
            let _ortho_view_79 = if ver >= CadVersion::R2000 { r.read_bs()? } else { 0 };
            let ortho_view_type = if ver >= CadVersion::R2000 { r.read_bs()? } else { 0 };
            doc.ucs_table.insert(Ucs {
                handle: obj_h,
                owner_handle: owner,
                name,
                origin,
                x_axis,
                y_axis,
                elevation,
                ortho_view_type,
                xdata: frame.eed.clone(),
                ..Default::default()
            });
        }
        0x41 => {
            // VPORT
            let r = &mut frame.main;
            let view_height = r.read_bd()?;
            let raw_width = r.read_bd()?;
            let aspect_ratio = if view_height.abs() > 1e-12 {
                raw_width / view_height
            } else {
                raw_width
            };
            let view_center = r.read_2rd()?;
            let view_target = r.read_3bd()?;
            let view_dir = r.read_3bd()?.to_vec3();
            let twist_angle = r.read_bd()?;
            let lens_length = r.read_bd()?;
            let front_clip = r.read_bd()?;
            let back_clip = r.read_bd()?;
            let mut view_mode = 0u16;
            if r.read_bit()? { view_mode |= 1; }
            if r.read_bit()? { view_mode |= 2; }
            if r.read_bit()? { view_mode |= 4; }
            if r.read_bit()? { view_mode |= 16; }
            let render_mode = if ver >= CadVersion::R2000 { r.read_rc()? } else { 0 };
            if ver >= CadVersion::R2007 {
                let _use_def_lights = r.read_bit()?;
                let _def_light_type = r.read_rc()?;
                let _brightness = r.read_bd()?;
                let _contrast = r.read_bd()?;
                let _ambient = frame.main.read_cmc(frame.strings.as_mut())?;
            }
            let r = &mut frame.main;
            let lower_left = r.read_2rd()?;
            let upper_right = r.read_2rd()?;
            if r.read_bit()? { view_mode |= 8; }
            let circle_zoom = r.read_bs()?;
            let _fast_zoom = r.read_bit()?;
            let _ucs_icon_0 = r.read_bit()?;
            let _ucs_icon_1 = r.read_bit()?;
            let grid_on = r.read_bit()?;
            let grid_spacing = r.read_2rd()?;
            let snap_on = r.read_bit()?;
            let snap_style = r.read_bit()?;
            let snap_isopair = r.read_bs()?;
            let _snap_angle = r.read_bd()?;
            let snap_base = r.read_2rd()?;
            let snap_spacing = r.read_2rd()?;
            doc.vports.insert(Vport {
                handle: obj_h,
                owner_handle: owner,
                name,
                view_height,
                aspect_ratio,
                view_center,
                view_target,
                view_dir,
                twist_angle,
                lens_length,
                front_clip,
                back_clip,
                view_mode,
                render_mode,
                snap_base,
                snap_spacing,
                grid_spacing,
                lower_left,
                upper_right,
                circle_zoom,
                snap_on,
                grid_on,
                snap_style,
                snap_isopair,
                xdata: frame.eed.clone(),
                ..Default::default()
            });
        }
        0x43 => {
            // APPID
            let unknown = frame.main.read_rc()?;
            doc.app_ids.insert(AppId {
                handle: obj_h,
                owner_handle: owner,
                name,
                flags: 0,
                no_save: unknown != 0,
                xdata: frame.eed.clone(),
            });
        }
        0x45 => {
            // DIMSTYLE
            let mut vars = crust_core::header::DimVars::default();
            if ver <= CadVersion::R14 {
                vars.dimtol = frame.main.read_bit()?;
                vars.dimlim = frame.main.read_bit()?;
                vars.dimtih = frame.main.read_bit()?;
                vars.dimtoh = frame.main.read_bit()?;
                vars.dimse1 = frame.main.read_bit()?;
                vars.dimse2 = frame.main.read_bit()?;
                vars.dimalt = frame.main.read_bit()?;
                vars.dimtofl = frame.main.read_bit()?;
                vars.dimsah = frame.main.read_bit()?;
                vars.dimtix = frame.main.read_bit()?;
                vars.dimsoxd = frame.main.read_bit()?;
                vars.dimaltd = i16::from(frame.main.read_rc()?);
                vars.dimzin = i16::from(frame.main.read_rc()?);
                vars.dimsd1 = frame.main.read_bit()?;
                vars.dimsd2 = frame.main.read_bit()?;
                vars.dimtolj = i16::from(frame.main.read_rc()?);
                vars.dimjust = i16::from(frame.main.read_rc()?);
                vars.dimatfit = i16::from(frame.main.read_rc()?);
                vars.dimupt = frame.main.read_bit()?;
                vars.dimtzin = i16::from(frame.main.read_rc()?);
                vars.dimaltz = i16::from(frame.main.read_rc()?);
                vars.dimalttz = i16::from(frame.main.read_rc()?);
                vars.dimtad = i16::from(frame.main.read_rc()?);
                vars.dimlunit = frame.main.read_bs()?;
                vars.dimaunit = frame.main.read_bs()?;
                vars.dimdec = frame.main.read_bs()?;
                vars.dimtdec = frame.main.read_bs()?;
                vars.dimaltu = frame.main.read_bs()?;
                vars.dimalttd = frame.main.read_bs()?;
                vars.dimscale = frame.main.read_bd()?;
                vars.dimasz = frame.main.read_bd()?;
                vars.dimexo = frame.main.read_bd()?;
                vars.dimdli = frame.main.read_bd()?;
                vars.dimexe = frame.main.read_bd()?;
                vars.dimrnd = frame.main.read_bd()?;
                vars.dimdle = frame.main.read_bd()?;
                vars.dimtp = frame.main.read_bd()?;
                vars.dimtm = frame.main.read_bd()?;
                vars.dimtxt = frame.main.read_bd()?;
                vars.dimcen = frame.main.read_bd()?;
                vars.dimtsz = frame.main.read_bd()?;
                vars.dimaltf = frame.main.read_bd()?;
                vars.dimlfac = frame.main.read_bd()?;
                vars.dimtvp = frame.main.read_bd()?;
                vars.dimtfac = frame.main.read_bd()?;
                vars.dimgap = frame.main.read_bd()?;
                vars.dimpost = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
                vars.dimapost = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
                vars.dimblk = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
                vars.dimblk1 = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
                vars.dimblk2 = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
                vars.dimclrd = frame.main.read_cmc(frame.strings.as_mut())?;
                vars.dimclre = frame.main.read_cmc(frame.strings.as_mut())?;
                vars.dimclrt = frame.main.read_cmc(frame.strings.as_mut())?;
            } else {
                vars.dimpost = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
                vars.dimapost = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
                vars.dimscale = frame.main.read_bd()?;
                vars.dimasz = frame.main.read_bd()?;
                vars.dimexo = frame.main.read_bd()?;
                vars.dimdli = frame.main.read_bd()?;
                vars.dimexe = frame.main.read_bd()?;
                vars.dimrnd = frame.main.read_bd()?;
                vars.dimdle = frame.main.read_bd()?;
                vars.dimtp = frame.main.read_bd()?;
                vars.dimtm = frame.main.read_bd()?;
                if ver >= CadVersion::R2007 {
                    vars.dimfxl = frame.main.read_bd()?;
                    vars.dimjogang = frame.main.read_bd()?;
                    vars.dimtfill = frame.main.read_bs()?;
                    vars.dimtfillclr = frame.main.read_cmc(frame.strings.as_mut())?;
                }
                vars.dimtol = frame.main.read_bit()?;
                vars.dimlim = frame.main.read_bit()?;
                vars.dimtih = frame.main.read_bit()?;
                vars.dimtoh = frame.main.read_bit()?;
                vars.dimse1 = frame.main.read_bit()?;
                vars.dimse2 = frame.main.read_bit()?;
                vars.dimtad = frame.main.read_bs()?;
                vars.dimzin = frame.main.read_bs()?;
                vars.dimazin = frame.main.read_bs()?;
                if ver >= CadVersion::R2007 {
                    vars.dimarcsym = frame.main.read_bs()?;
                }
                vars.dimtxt = frame.main.read_bd()?;
                vars.dimcen = frame.main.read_bd()?;
                vars.dimtsz = frame.main.read_bd()?;
                vars.dimaltf = frame.main.read_bd()?;
                vars.dimlfac = frame.main.read_bd()?;
                vars.dimtvp = frame.main.read_bd()?;
                vars.dimtfac = frame.main.read_bd()?;
                vars.dimgap = frame.main.read_bd()?;
                let _dimaltrnd = frame.main.read_bd()?;
                vars.dimalt = frame.main.read_bit()?;
                vars.dimaltd = frame.main.read_bs()?;
                vars.dimtofl = frame.main.read_bit()?;
                vars.dimsah = frame.main.read_bit()?;
                vars.dimtix = frame.main.read_bit()?;
                vars.dimsoxd = frame.main.read_bit()?;
                vars.dimclrd = frame.main.read_cmc(frame.strings.as_mut())?;
                vars.dimclre = frame.main.read_cmc(frame.strings.as_mut())?;
                vars.dimclrt = frame.main.read_cmc(frame.strings.as_mut())?;
                vars.dimadec = frame.main.read_bs()?;
                vars.dimdec = frame.main.read_bs()?;
                vars.dimtdec = frame.main.read_bs()?;
                vars.dimaltu = frame.main.read_bs()?;
                vars.dimalttd = frame.main.read_bs()?;
                vars.dimaunit = frame.main.read_bs()?;
                vars.dimfrac = frame.main.read_bs()?;
                vars.dimlunit = frame.main.read_bs()?;
                vars.dimdsep = char::from_u32(frame.main.read_bs()? as u16 as u32).unwrap_or('.');
                vars.dimtmove = frame.main.read_bs()?;
                vars.dimjust = frame.main.read_bs()?;
                vars.dimsd1 = frame.main.read_bit()?;
                vars.dimsd2 = frame.main.read_bit()?;
                vars.dimtolj = frame.main.read_bs()?;
                vars.dimtzin = frame.main.read_bs()?;
                vars.dimaltz = frame.main.read_bs()?;
                vars.dimalttz = frame.main.read_bs()?;
                vars.dimupt = frame.main.read_bit()?;
                vars.dimatfit = frame.main.read_bs()?;
                if ver >= CadVersion::R2007 {
                    vars.dimfxlon = frame.main.read_bit()?;
                }
                if ver >= CadVersion::R2010 {
                    vars.dimtxtdirection = frame.main.read_bit()?;
                    vars.dimaltmzf = frame.main.read_bd()?;
                    vars.dimaltmzs = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
                    vars.dimmzf = frame.main.read_bd()?;
                    vars.dimmzs = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
                }
                vars.dimlwd = LineWeight::from_dwg_index((frame.main.read_bs()? & 0xFF) as u8);
                vars.dimlwe = LineWeight::from_dwg_index((frame.main.read_bs()? & 0xFF) as u8);
            }
            let _unk_b = frame.main.read_bit()?;
            let hr = &mut frame.handles;
            let _dim_ctrl = if hr.remaining_bits() >= 8 { hr.read_handle(obj_h)?.1 } else { Handle::NULL };
            vars.dimtxsty_handle = if hr.remaining_bits() >= 8 { hr.read_handle(obj_h)?.1 } else { Handle::NULL };
            if ver >= CadVersion::R2000 {
                vars.dimldrblk_handle = if hr.remaining_bits() >= 8 { hr.read_handle(obj_h)?.1 } else { Handle::NULL };
                vars.dimblk_handle = if hr.remaining_bits() >= 8 { hr.read_handle(obj_h)?.1 } else { Handle::NULL };
                vars.dimblk1_handle = if hr.remaining_bits() >= 8 { hr.read_handle(obj_h)?.1 } else { Handle::NULL };
                vars.dimblk2_handle = if hr.remaining_bits() >= 8 { hr.read_handle(obj_h)?.1 } else { Handle::NULL };
            }
            if ver >= CadVersion::R2007 {
                vars.dimltype_handle = if hr.remaining_bits() >= 8 { hr.read_handle(obj_h)?.1 } else { Handle::NULL };
                vars.dimltex1_handle = if hr.remaining_bits() >= 8 { hr.read_handle(obj_h)?.1 } else { Handle::NULL };
                vars.dimltex2_handle = if hr.remaining_bits() >= 8 { hr.read_handle(obj_h)?.1 } else { Handle::NULL };
            }
            doc.dim_styles.insert(DimStyle {
                handle: obj_h,
                owner_handle: owner,
                name,
                flags: 0,
                vars,
                xdata: frame.eed.clone(),
            });
        }
        _ => {}
    }

    Ok(())
}

/// Serializes any [`TableRecord`] into `(ot, main, optional_strings, handles)`.
pub fn write_block_record(
    blk: &BlockRecord,
    owner: Handle,
    version: CadVersion,
    cp: crust_core::codepage::CodePage,
) -> (u16, BitWriter, BitWriter, BitWriter) {
    let mut w = BitWriter::new(version, cp);
    let mut ss = BitWriter::new(version, cp);
    let mut hw = BitWriter::new(version, cp);
    write_non_entity_header(owner, &[], Handle::NULL, &mut w, &mut hw);

    let mut ss_mut = if version.uses_string_stream_dwg() {
        Some(&mut ss)
    } else {
        None
    };
    write_str_to(ss_mut.as_deref_mut(), &mut w, &blk.name);
    write_xref_dependant_bits(&mut w);

    w.write_bit(blk.is_anonymous);
    w.write_bit(blk.has_attributes);
    w.write_bit(blk.is_xref);
    w.write_bit(blk.xref_is_overlaid);
    if version >= CadVersion::R2000 {
        w.write_bit(blk.is_loaded);
    }
    if version >= CadVersion::R2004 && !blk.is_xref && !blk.xref_is_overlaid {
        w.write_bl_u32(blk.entity_handles.len() as u32);
    }
    w.write_3bd(blk.origin);
    write_str_to(ss_mut.as_deref_mut(), &mut w, &blk.xref_path);
    if version >= CadVersion::R2000 {
        w.write_rc(0); // 0 inserts terminator
        write_str_to(ss_mut.as_deref_mut(), &mut w, &blk.description);
        w.write_bl_u32(blk.preview_icon.len() as u32);
        if !blk.preview_icon.is_empty() {
            w.write_bytes(&blk.preview_icon);
        }
    }
    if version >= CadVersion::R2007 {
        w.write_bs(blk.insert_units);
        w.write_bit(blk.explodable);
        w.write_rc(blk.scalability);
    }

    hw.write_handle(5, Handle::NULL);
    hw.write_handle(3, blk.block_begin_handle);
    if version <= CadVersion::R2000 && !blk.is_xref && !blk.xref_is_overlaid {
        let first = blk.entity_handles.first().copied().unwrap_or(Handle::NULL);
        let last = blk.entity_handles.last().copied().unwrap_or(Handle::NULL);
        hw.write_handle(4, first);
        hw.write_handle(4, last);
    } else if version >= CadVersion::R2004 {
        for &eh in &blk.entity_handles {
            hw.write_handle(3, eh);
        }
    }
    hw.write_handle(3, blk.endblk_handle);
    if version >= CadVersion::R2000 {
        hw.write_handle(4, blk.layout_handle);
    }

    let _ = ss_mut;
    (0x31, w, ss, hw)
}

pub fn write_layer_record(
    lay: &Layer,
    owner: Handle,
    version: CadVersion,
    cp: crust_core::codepage::CodePage,
) -> (u16, BitWriter, BitWriter, BitWriter) {
    let mut w = BitWriter::new(version, cp);
    let mut ss = BitWriter::new(version, cp);
    let mut hw = BitWriter::new(version, cp);
    write_non_entity_header(owner, &[], Handle::NULL, &mut w, &mut hw);
    let mut ss_mut = if version.uses_string_stream_dwg() {
        Some(&mut ss)
    } else {
        None
    };
    write_str_to(ss_mut.as_deref_mut(), &mut w, &lay.name);
    write_xref_dependant_bits(&mut w);

    if version <= CadVersion::R14 {
        w.write_bit(lay.is_frozen);
        w.write_bit(!lay.is_on);
        w.write_bit(lay.is_frozen_in_new_vp);
        w.write_bit(lay.is_locked);
    } else {
        let mut values = 0u16;
        if lay.is_frozen { values |= 1; }
        if !lay.is_on { values |= 2; }
        if lay.is_frozen_in_new_vp { values |= 4; }
        if lay.is_locked { values |= 8; }
        if lay.plottable { values |= 16; }
        values |= u16::from(lay.lineweight.to_dwg_index() & 0x1F) << 5;
        w.write_bs_u16(values);
    }
    w.write_cmc(&lay.color, ss_mut.as_deref_mut());
    hw.write_handle(5, owner);
    if version >= CadVersion::R2000 {
        hw.write_handle(5, lay.plotstyle_handle);
    }
    if version >= CadVersion::R2007 {
        hw.write_handle(5, lay.material_handle);
    }
    hw.write_handle(5, lay.linetype_handle);
    let _ = ss_mut;
    (0x33, w, ss, hw)
}

pub fn write_style_record(
    sty: &TextStyle,
    owner: Handle,
    version: CadVersion,
    cp: crust_core::codepage::CodePage,
) -> (u16, BitWriter, BitWriter, BitWriter) {
    let mut w = BitWriter::new(version, cp);
    let mut ss = BitWriter::new(version, cp);
    let mut hw = BitWriter::new(version, cp);
    write_non_entity_header(owner, &[], Handle::NULL, &mut w, &mut hw);
    let mut ss_mut = if version.uses_string_stream_dwg() {
        Some(&mut ss)
    } else {
        None
    };
    write_str_to(ss_mut.as_deref_mut(), &mut w, &sty.name);
    write_xref_dependant_bits(&mut w);

    w.write_bit(sty.is_shape_file);
    w.write_bit(sty.is_vertical);
    w.write_bd(sty.fixed_height);
    w.write_bd(sty.width_factor);
    w.write_bd(sty.oblique_angle);
    w.write_rc(sty.text_gen_flags);
    w.write_bd(sty.last_height);
    write_str_to(ss_mut.as_deref_mut(), &mut w, &sty.font_file);
    write_str_to(ss_mut.as_deref_mut(), &mut w, &sty.bigfont_file);
    hw.write_handle(5, owner);
    let _ = ss_mut;
    (0x35, w, ss, hw)
}

pub fn write_ltype_record(
    lt: &Linetype,
    owner: Handle,
    version: CadVersion,
    cp: crust_core::codepage::CodePage,
) -> (u16, BitWriter, BitWriter, BitWriter) {
    let mut w = BitWriter::new(version, cp);
    let mut ss = BitWriter::new(version, cp);
    let mut hw = BitWriter::new(version, cp);
    write_non_entity_header(owner, &[], Handle::NULL, &mut w, &mut hw);
    let mut ss_mut = if version.uses_string_stream_dwg() {
        Some(&mut ss)
    } else {
        None
    };
    write_str_to(ss_mut.as_deref_mut(), &mut w, &lt.name);
    write_xref_dependant_bits(&mut w);

    write_str_to(ss_mut.as_deref_mut(), &mut w, &lt.description);
    w.write_bd(lt.pattern_length);
    w.write_rc(lt.alignment as u8);
    w.write_rc(lt.dashes.len() as u8);
    let mut has_text_area = false;
    for d in &lt.dashes {
        w.write_bd(d.length);
        w.write_bs(d.shape_number);
        w.write_rd(d.offset.x);
        w.write_rd(d.offset.y);
        w.write_bd(d.scale);
        w.write_bd(d.rotation);
        w.write_bs(d.complex_flags);
        if (d.complex_flags & 0x02) != 0 {
            has_text_area = true;
        }
    }
    if version <= CadVersion::R2004 {
        w.write_bytes(&[0u8; 256]);
    } else if has_text_area {
        w.write_bytes(&[0u8; 512]);
    }
    hw.write_handle(5, owner);
    for _ in &lt.dashes {
        hw.write_handle(5, Handle::NULL);
    }
    let _ = ss_mut;
    (0x39, w, ss, hw)
}

pub fn write_view_record(
    vw: &View,
    owner: Handle,
    version: CadVersion,
    cp: crust_core::codepage::CodePage,
) -> (u16, BitWriter, BitWriter, BitWriter) {
    let mut w = BitWriter::new(version, cp);
    let mut ss = BitWriter::new(version, cp);
    let mut hw = BitWriter::new(version, cp);
    write_non_entity_header(owner, &[], Handle::NULL, &mut w, &mut hw);
    let mut ss_mut = if version.uses_string_stream_dwg() {
        Some(&mut ss)
    } else {
        None
    };
    write_str_to(ss_mut.as_deref_mut(), &mut w, &vw.name);
    write_xref_dependant_bits(&mut w);

    w.write_bd(vw.view_height);
    w.write_bd(vw.view_width);
    w.write_2rd(vw.view_center);
    w.write_3bd(vw.target);
    w.write_3bd(vw.view_dir.to_point3());
    w.write_bd(vw.twist_angle);
    w.write_bd(vw.lens_length);
    w.write_bd(vw.front_clip);
    w.write_bd(vw.back_clip);
    w.write_bit((vw.view_mode & 1) != 0);
    w.write_bit((vw.view_mode & 2) != 0);
    w.write_bit((vw.view_mode & 4) != 0);
    w.write_bit((vw.view_mode & 16) != 0);
    if version >= CadVersion::R2000 {
        w.write_rc(vw.render_mode);
    }
    if version >= CadVersion::R2007 {
        w.write_bit(false);
        w.write_rc(0);
        w.write_bd(0.0);
        w.write_bd(0.0);
        w.write_cmc(&crust_core::style::Color::ByLayer, ss_mut.as_deref_mut());
    }
    w.write_bit(vw.is_pspace);
    if version >= CadVersion::R2000 {
        w.write_bit(vw.has_associated_ucs);
        if vw.has_associated_ucs {
            w.write_3bd(vw.ucs_origin);
            w.write_3bd(vw.ucs_xdir.to_point3());
            w.write_3bd(vw.ucs_ydir.to_point3());
            w.write_bd(vw.ucs_elevation);
            w.write_bs(vw.ucs_ortho_type);
        }
    }
    hw.write_handle(5, owner);
    let _ = ss_mut;
    (0x3D, w, ss, hw)
}

pub fn write_ucs_record(
    u: &Ucs,
    owner: Handle,
    version: CadVersion,
    cp: crust_core::codepage::CodePage,
) -> (u16, BitWriter, BitWriter, BitWriter) {
    let mut w = BitWriter::new(version, cp);
    let mut ss = BitWriter::new(version, cp);
    let mut hw = BitWriter::new(version, cp);
    write_non_entity_header(owner, &[], Handle::NULL, &mut w, &mut hw);
    let mut ss_mut = if version.uses_string_stream_dwg() {
        Some(&mut ss)
    } else {
        None
    };
    write_str_to(ss_mut.as_deref_mut(), &mut w, &u.name);
    write_xref_dependant_bits(&mut w);

    w.write_3bd(u.origin);
    w.write_3bd(u.x_axis.to_point3());
    w.write_3bd(u.y_axis.to_point3());
    if version >= CadVersion::R2000 {
        w.write_bd(u.elevation);
        w.write_bs(u.ortho_view_type);
        w.write_bs(u.ortho_view_type);
    }
    hw.write_handle(5, owner);
    if version >= CadVersion::R2000 {
        hw.write_handle(5, Handle::NULL);
        hw.write_handle(5, Handle::NULL);
    }
    let _ = ss_mut;
    (0x3F, w, ss, hw)
}

pub fn write_vport_record(
    vp: &Vport,
    owner: Handle,
    version: CadVersion,
    cp: crust_core::codepage::CodePage,
) -> (u16, BitWriter, BitWriter, BitWriter) {
    let mut w = BitWriter::new(version, cp);
    let mut ss = BitWriter::new(version, cp);
    let mut hw = BitWriter::new(version, cp);
    write_non_entity_header(owner, &[], Handle::NULL, &mut w, &mut hw);
    let mut ss_mut = if version.uses_string_stream_dwg() {
        Some(&mut ss)
    } else {
        None
    };
    write_str_to(ss_mut.as_deref_mut(), &mut w, &vp.name);
    write_xref_dependant_bits(&mut w);

    w.write_bd(vp.view_height);
    w.write_bd(vp.aspect_ratio * vp.view_height);
    w.write_2rd(vp.view_center);
    w.write_3bd(vp.view_target);
    w.write_3bd(vp.view_dir.to_point3());
    w.write_bd(vp.twist_angle);
    w.write_bd(vp.lens_length);
    w.write_bd(vp.front_clip);
    w.write_bd(vp.back_clip);
    w.write_bit((vp.view_mode & 1) != 0);
    w.write_bit((vp.view_mode & 2) != 0);
    w.write_bit((vp.view_mode & 4) != 0);
    w.write_bit((vp.view_mode & 16) != 0);
    if version >= CadVersion::R2000 {
        w.write_rc(vp.render_mode);
    }
    if version >= CadVersion::R2007 {
        w.write_bit(false);
        w.write_rc(0);
        w.write_bd(0.0);
        w.write_bd(0.0);
        w.write_cmc(&crust_core::style::Color::ByLayer, ss_mut.as_deref_mut());
    }
    w.write_2rd(vp.lower_left);
    w.write_2rd(vp.upper_right);
    w.write_bit((vp.view_mode & 8) != 0);
    w.write_bs(vp.circle_zoom);
    w.write_bit(true);
    w.write_bit(true);
    w.write_bit(false);
    w.write_bit(vp.grid_on);
    w.write_2rd(vp.grid_spacing);
    w.write_bit(vp.snap_on);
    w.write_bit(vp.snap_style);
    w.write_bs(vp.snap_isopair);
    w.write_bd(0.0);
    w.write_2rd(vp.snap_base);
    w.write_2rd(vp.snap_spacing);
    if version >= CadVersion::R2000 {
        w.write_bit(false);
        w.write_bit(false);
        w.write_3bd(vp.ucs_origin);
        w.write_3bd(vp.ucs_xdir.to_point3());
        w.write_3bd(vp.ucs_ydir.to_point3());
        w.write_bd(vp.ucs_elevation);
        w.write_bs(vp.ucs_ortho_type);
    }
    if version >= CadVersion::R2007 {
        w.write_bs(0);
        w.write_bs(5);
    }
    hw.write_handle(5, owner);
    if version >= CadVersion::R2007 {
        hw.write_handle(5, Handle::NULL);
        hw.write_handle(5, Handle::NULL);
        hw.write_handle(5, Handle::NULL);
    }
    if version >= CadVersion::R2000 {
        hw.write_handle(5, Handle::NULL);
        hw.write_handle(5, Handle::NULL);
    }
    let _ = ss_mut;
    (0x41, w, ss, hw)
}

pub fn write_appid_record(
    app: &AppId,
    owner: Handle,
    version: CadVersion,
    cp: crust_core::codepage::CodePage,
) -> (u16, BitWriter, BitWriter, BitWriter) {
    let mut w = BitWriter::new(version, cp);
    let mut ss = BitWriter::new(version, cp);
    let mut hw = BitWriter::new(version, cp);
    write_non_entity_header(owner, &[], Handle::NULL, &mut w, &mut hw);
    let mut ss_mut = if version.uses_string_stream_dwg() {
        Some(&mut ss)
    } else {
        None
    };
    write_str_to(ss_mut.as_deref_mut(), &mut w, &app.name);
    write_xref_dependant_bits(&mut w);
    w.write_rc(u8::from(app.no_save));
    hw.write_handle(5, owner);
    let _ = ss_mut;
    (0x43, w, ss, hw)
}

pub fn write_dimstyle_record(
    ds: &DimStyle,
    owner: Handle,
    version: CadVersion,
    cp: crust_core::codepage::CodePage,
) -> (u16, BitWriter, BitWriter, BitWriter) {
    let mut w = BitWriter::new(version, cp);
    let mut ss = BitWriter::new(version, cp);
    let mut hw = BitWriter::new(version, cp);
    write_non_entity_header(owner, &[], Handle::NULL, &mut w, &mut hw);
    let mut ss_mut = if version.uses_string_stream_dwg() {
        Some(&mut ss)
    } else {
        None
    };
    write_str_to(ss_mut.as_deref_mut(), &mut w, &ds.name);
    write_xref_dependant_bits(&mut w);

    let v = &ds.vars;
    if version <= CadVersion::R14 {
        w.write_bit(v.dimtol);
        w.write_bit(v.dimlim);
        w.write_bit(v.dimtih);
        w.write_bit(v.dimtoh);
        w.write_bit(v.dimse1);
        w.write_bit(v.dimse2);
        w.write_bit(v.dimalt);
        w.write_bit(v.dimtofl);
        w.write_bit(v.dimsah);
        w.write_bit(v.dimtix);
        w.write_bit(v.dimsoxd);
        w.write_rc(v.dimaltd as u8);
        w.write_rc(v.dimzin as u8);
        w.write_bit(v.dimsd1);
        w.write_bit(v.dimsd2);
        w.write_rc(v.dimtolj as u8);
        w.write_rc(v.dimjust as u8);
        w.write_rc(v.dimatfit as u8);
        w.write_bit(v.dimupt);
        w.write_rc(v.dimtzin as u8);
        w.write_rc(v.dimaltz as u8);
        w.write_rc(v.dimalttz as u8);
        w.write_rc(v.dimtad as u8);
        w.write_bs(v.dimlunit);
        w.write_bs(v.dimaunit);
        w.write_bs(v.dimdec);
        w.write_bs(v.dimtdec);
        w.write_bs(v.dimaltu);
        w.write_bs(v.dimalttd);
        w.write_bd(v.dimscale);
        w.write_bd(v.dimasz);
        w.write_bd(v.dimexo);
        w.write_bd(v.dimdli);
        w.write_bd(v.dimexe);
        w.write_bd(v.dimrnd);
        w.write_bd(v.dimdle);
        w.write_bd(v.dimtp);
        w.write_bd(v.dimtm);
        w.write_bd(v.dimtxt);
        w.write_bd(v.dimcen);
        w.write_bd(v.dimtsz);
        w.write_bd(v.dimaltf);
        w.write_bd(v.dimlfac);
        w.write_bd(v.dimtvp);
        w.write_bd(v.dimtfac);
        w.write_bd(v.dimgap);
        write_str_to(ss_mut.as_deref_mut(), &mut w, &v.dimpost);
        write_str_to(ss_mut.as_deref_mut(), &mut w, &v.dimapost);
        write_str_to(ss_mut.as_deref_mut(), &mut w, &v.dimblk);
        write_str_to(ss_mut.as_deref_mut(), &mut w, &v.dimblk1);
        write_str_to(ss_mut.as_deref_mut(), &mut w, &v.dimblk2);
        w.write_cmc(&v.dimclrd, ss_mut.as_deref_mut());
        w.write_cmc(&v.dimclre, ss_mut.as_deref_mut());
        w.write_cmc(&v.dimclrt, ss_mut.as_deref_mut());
    } else {
        write_str_to(ss_mut.as_deref_mut(), &mut w, &v.dimpost);
        write_str_to(ss_mut.as_deref_mut(), &mut w, &v.dimapost);
        w.write_bd(v.dimscale);
        w.write_bd(v.dimasz);
        w.write_bd(v.dimexo);
        w.write_bd(v.dimdli);
        w.write_bd(v.dimexe);
        w.write_bd(v.dimrnd);
        w.write_bd(v.dimdle);
        w.write_bd(v.dimtp);
        w.write_bd(v.dimtm);
        if version >= CadVersion::R2007 {
            w.write_bd(v.dimfxl);
            w.write_bd(v.dimjogang);
            w.write_bs(v.dimtfill);
            w.write_cmc(&v.dimtfillclr, ss_mut.as_deref_mut());
        }
        w.write_bit(v.dimtol);
        w.write_bit(v.dimlim);
        w.write_bit(v.dimtih);
        w.write_bit(v.dimtoh);
        w.write_bit(v.dimse1);
        w.write_bit(v.dimse2);
        w.write_bs(v.dimtad);
        w.write_bs(v.dimzin);
        w.write_bs(v.dimazin);
        if version >= CadVersion::R2007 {
            w.write_bs(v.dimarcsym);
        }
        w.write_bd(v.dimtxt);
        w.write_bd(v.dimcen);
        w.write_bd(v.dimtsz);
        w.write_bd(v.dimaltf);
        w.write_bd(v.dimlfac);
        w.write_bd(v.dimtvp);
        w.write_bd(v.dimtfac);
        w.write_bd(v.dimgap);
        w.write_bd(0.0); // dimaltrnd
        w.write_bit(v.dimalt);
        w.write_bs(v.dimaltd);
        w.write_bit(v.dimtofl);
        w.write_bit(v.dimsah);
        w.write_bit(v.dimtix);
        w.write_bit(v.dimsoxd);
        w.write_cmc(&v.dimclrd, ss_mut.as_deref_mut());
        w.write_cmc(&v.dimclre, ss_mut.as_deref_mut());
        w.write_cmc(&v.dimclrt, ss_mut.as_deref_mut());
        w.write_bs(v.dimadec);
        w.write_bs(v.dimdec);
        w.write_bs(v.dimtdec);
        w.write_bs(v.dimaltu);
        w.write_bs(v.dimalttd);
        w.write_bs(v.dimaunit);
        w.write_bs(v.dimfrac);
        w.write_bs(v.dimlunit);
        w.write_bs(v.dimdsep as i16);
        w.write_bs(v.dimtmove);
        w.write_bs(v.dimjust);
        w.write_bit(v.dimsd1);
        w.write_bit(v.dimsd2);
        w.write_bs(v.dimtolj);
        w.write_bs(v.dimtzin);
        w.write_bs(v.dimaltz);
        w.write_bs(v.dimalttz);
        w.write_bit(v.dimupt);
        w.write_bs(v.dimatfit);
        if version >= CadVersion::R2007 {
            w.write_bit(v.dimfxlon);
        }
        if version >= CadVersion::R2010 {
            w.write_bit(v.dimtxtdirection);
            w.write_bd(v.dimaltmzf);
            write_str_to(ss_mut.as_deref_mut(), &mut w, &v.dimaltmzs);
            w.write_bd(v.dimmzf);
            write_str_to(ss_mut.as_deref_mut(), &mut w, &v.dimmzs);
        }
        w.write_bs(i16::from(v.dimlwd.to_dwg_index()));
        w.write_bs(i16::from(v.dimlwe.to_dwg_index()));
    }
    w.write_bit(false);
    hw.write_handle(5, owner);
    hw.write_handle(5, v.dimtxsty_handle);
    if version >= CadVersion::R2000 {
        hw.write_handle(5, v.dimldrblk_handle);
        hw.write_handle(5, v.dimblk_handle);
        hw.write_handle(5, v.dimblk1_handle);
        hw.write_handle(5, v.dimblk2_handle);
    }
    if version >= CadVersion::R2007 {
        hw.write_handle(5, v.dimltype_handle);
        hw.write_handle(5, v.dimltex1_handle);
        hw.write_handle(5, v.dimltex2_handle);
    }
    let _ = ss_mut;
    (0x45, w, ss, hw)
}
