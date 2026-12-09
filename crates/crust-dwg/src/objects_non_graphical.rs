//! DWG non-graphical database object codecs (`DICTIONARY`, `XRECORD`, `LAYOUT`, `SORTENTSTABLE`, etc.).

use crate::bitstream::{read_str_from, write_str_to, BitWriter};
use crate::objects_common::{
    read_non_entity_header, write_non_entity_header, ParsedObjectFrame,
};
use crust_core::codepage::CodePage;
use crust_core::entities::UnderlayKind;
use crust_core::error::Result;
use crust_core::handle::Handle;
use crust_core::objects::*;
use crust_core::version::CadVersion;
use crust_core::Document;
use indexmap::IndexMap;

/// Decodes any non-graphical DWG object (`DICTIONARY` `0x2A`, `GROUP` `0x48`, `MLINESTYLE` `0x49`,
/// or class-dispatched `>= 500` objects).
pub fn read_non_graphical_object(
    frame: &mut ParsedObjectFrame<'_>,
    doc: &Document,
) -> Result<CadObject> {
    let ver = frame.main.version;
    let obj_h = frame.handle;
    let ot = frame.obj_type;
    let dxf_name = doc
        .classes
        .get_by_number(ot)
        .map(|c| c.dxf_name.to_ascii_uppercase())
        .unwrap_or_default();

    let (owner_handle, reactors, xdic_handle) = read_non_entity_header(frame)?;
    let common = CadObjectCommon {
        handle: obj_h,
        owner_handle,
        reactors,
        xdic_handle,
        xdata: frame.eed.clone(),
    };

    let kind = match (ot, dxf_name.as_str()) {
        (0x2A, _) | (_, "DICTIONARY") => {
            CadObjectKind::Dictionary(read_dictionary(frame, obj_h, ver)?)
        }
        (_, "ACDBDICTIONARYWDFLT") => {
            let dictionary = read_dictionary(frame, obj_h, ver)?;
            let default_handle = if frame.handles.remaining_bits() >= 8 {
                frame.handles.read_handle(obj_h)?.1
            } else {
                Handle::NULL
            };
            CadObjectKind::DictionaryWithDefault(DictionaryWithDefaultObject {
                dictionary,
                default_handle,
            })
        }
        (0x50, _) | (_, "ACDBPLACEHOLDER") => CadObjectKind::Placeholder,
        (0x4F, _) | (_, "XRECORD") => {
            let num_bytes = (frame.main.read_bl_u32()? as usize).min(10_000_000);
            let cloning = if ver >= CadVersion::R2000 {
                frame.main.read_bs_u16()?
            } else {
                1
            };
            let raw = if num_bytes <= frame.main.remaining_bits() / 8 {
                frame.main.read_bytes(num_bytes)?
            } else {
                Vec::new()
            };
            let entries = decode_xrecord_entries(&raw, ver, frame.main.codepage);
            CadObjectKind::XRecord(XRecordObject {
                duplicate_cloning: cloning,
                entries,
            })
        }
        (_, "PLOTSETTINGS") => CadObjectKind::PlotSettings(read_plot_settings(frame)?),
        (0x52, _) | (_, "LAYOUT") => {
            let ps = read_plot_settings(frame)?;
            let name = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
            let tab_order = frame.main.read_bl()?;
            let control_flags = frame.main.read_bs()?;
            let ucs_origin = frame.main.read_3bd()?;
            let limmin = frame.main.read_2rd()?;
            let limmax = frame.main.read_2rd()?;
            let insbase = frame.main.read_3bd()?;
            let ucs_xdir = frame.main.read_3bd()?.to_vec3();
            let ucs_ydir = frame.main.read_3bd()?.to_vec3();
            let elevation = frame.main.read_bd()?;
            let ucs_ortho_type = frame.main.read_bs()?;
            let extmin = frame.main.read_3bd()?;
            let extmax = frame.main.read_3bd()?;
            let vp_count = if ver >= CadVersion::R2004 {
                frame.main.read_bl_u32()? as usize
            } else {
                0
            };
            let block_record_handle = if frame.handles.remaining_bits() >= 8 {
                frame.handles.read_handle(obj_h)?.1
            } else {
                Handle::NULL
            };
            let last_viewport_handle = if frame.handles.remaining_bits() >= 8 {
                frame.handles.read_handle(obj_h)?.1
            } else {
                Handle::NULL
            };
            let base_ucs_handle = if frame.handles.remaining_bits() >= 8 {
                frame.handles.read_handle(obj_h)?.1
            } else {
                Handle::NULL
            };
            let ucs_handle = if frame.handles.remaining_bits() >= 8 {
                frame.handles.read_handle(obj_h)?.1
            } else {
                Handle::NULL
            };
            for _ in 0..vp_count.min(4096) {
                if frame.handles.remaining_bits() >= 8 {
                    let _ = frame.handles.read_handle(obj_h)?;
                }
            }
            CadObjectKind::Layout(LayoutObject {
                plot_settings: ps,
                name,
                control_flags,
                tab_order,
                limmin,
                limmax,
                insbase,
                extmin,
                extmax,
                elevation,
                ucs_origin,
                ucs_xdir,
                ucs_ydir,
                ucs_ortho_type,
                block_record_handle,
                last_viewport_handle,
                ucs_handle,
                base_ucs_handle,
            })
        }
        (0x49, _) | (_, "MLINESTYLE") => {
            let name = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
            let description = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
            let flags = frame.main.read_bs()?;
            let fill_color = frame.main.read_cmc(frame.strings.as_mut())?;
            let start_angle = frame.main.read_bd()?;
            let end_angle = frame.main.read_bd()?;
            let n_el = usize::from(frame.main.read_rc()?);
            let mut elements = Vec::with_capacity(n_el);
            for _ in 0..n_el {
                let offset = frame.main.read_bd()?;
                let color = frame.main.read_cmc(frame.strings.as_mut())?;
                let lt_idx = if ver >= CadVersion::R2018 {
                    if frame.handles.remaining_bits() >= 8 {
                        let _ = frame.handles.read_handle(obj_h);
                    }
                    0
                } else {
                    frame.main.read_bs()?
                };
                elements.push(MLineStyleElement {
                    offset,
                    color,
                    linetype_index: lt_idx,
                    linetype_name: "BYLAYER".to_string(),
                });
            }
            CadObjectKind::MLineStyle(MLineStyleObject {
                name,
                flags,
                description,
                fill_color,
                start_angle,
                end_angle,
                elements,
            })
        }
        (0x48, _) | (_, "GROUP") => {
            let description = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
            let unnamed = frame.main.read_bs()? != 0;
            let selectable = frame.main.read_bs()? != 0;
            let count = (frame.main.read_bl_u32()? as usize).min(1_000_000);
            let mut entity_handles = Vec::with_capacity(count);
            for _ in 0..count {
                if frame.handles.remaining_bits() >= 8 {
                    entity_handles.push(frame.handles.read_handle(obj_h)?.1);
                }
            }
            CadObjectKind::Group(GroupObject {
                description,
                unnamed,
                selectable,
                entity_handles,
            })
        }
        (_, "DICTIONARYVAR") => {
            let schema = frame.main.read_rc()?;
            let value = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
            CadObjectKind::DictionaryVar(DictionaryVarObject { schema, value })
        }
        (_, "SORTENTSTABLE") => {
            // Errata: block_handle is first in HANDLES stream; sorthands live in MAIN stream!
            let block_handle = if frame.handles.remaining_bits() >= 8 {
                frame.handles.read_handle(obj_h)?.1
            } else {
                Handle::NULL
            };
            let count = (frame.main.read_bl_u32()? as usize).min(1_000_000);
            let mut entries = Vec::with_capacity(count);
            for _ in 0..count {
                let sort_h = if frame.main.remaining_bits() >= 8 {
                    frame.main.read_handle(Handle::NULL)?.1
                } else {
                    Handle::NULL
                };
                let ent_h = if frame.handles.remaining_bits() >= 8 {
                    frame.handles.read_handle(obj_h)?.1
                } else {
                    Handle::NULL
                };
                entries.push((sort_h, ent_h));
            }
            CadObjectKind::SortEntsTable(SortEntsTableObject {
                block_handle,
                entries,
            })
        }
        (_, "IMAGEDEF") => CadObjectKind::ImageDef(ImageDefObject {
            class_version: frame.main.read_bl()?,
            image_size: frame.main.read_2rd()?,
            file_path: read_str_from(frame.strings.as_mut(), &mut frame.main)?,
            loaded: frame.main.read_bit()?,
            resolution_units: i16::from(frame.main.read_rc()?),
            pixel_size: frame.main.read_2rd()?,
        }),
        (_, "IMAGEDEF_REACTOR") => CadObjectKind::ImageDefReactor(ImageDefReactorObject {
            class_version: frame.main.read_bl()?,
            image_handle: if frame.handles.remaining_bits() >= 8 {
                frame.handles.read_handle(obj_h)?.1
            } else {
                Handle::NULL
            },
        }),
        (_, "PDFDEFINITION") => CadObjectKind::UnderlayDefinition(UnderlayDefinitionObject {
            kind: UnderlayKind::Pdf,
            file_path: read_str_from(frame.strings.as_mut(), &mut frame.main)?,
            item_name: read_str_from(frame.strings.as_mut(), &mut frame.main)?,
        }),
        (_, "DWFDEFINITION") => CadObjectKind::UnderlayDefinition(UnderlayDefinitionObject {
            kind: UnderlayKind::Dwf,
            file_path: read_str_from(frame.strings.as_mut(), &mut frame.main)?,
            item_name: read_str_from(frame.strings.as_mut(), &mut frame.main)?,
        }),
        (_, "DGNDEFINITION") => CadObjectKind::UnderlayDefinition(UnderlayDefinitionObject {
            kind: UnderlayKind::Dgn,
            file_path: read_str_from(frame.strings.as_mut(), &mut frame.main)?,
            item_name: read_str_from(frame.strings.as_mut(), &mut frame.main)?,
        }),
        (_, "SCALE") => CadObjectKind::Scale(ScaleObject {
            name: read_str_from(frame.strings.as_mut(), &mut frame.main)?,
            paper_units: frame.main.read_bd()?,
            drawing_units: frame.main.read_bd()?,
            is_unit_scale: frame.main.read_bit()?,
        }),
        (_, "MLEADERSTYLE") => CadObjectKind::MLeaderStyle(MLeaderStyleObject {
            name: read_str_from(frame.strings.as_mut(), &mut frame.main)?,
            content_type: frame.main.read_bs()?,
            leader_type: frame.main.read_bs()?,
            arrow_size: frame.main.read_bd()?,
            text_height: frame.main.read_bd()?,
            dogleg_length: frame.main.read_bd()?,
            scale: frame.main.read_bd()?,
            ..Default::default()
        }),
        (_, "TABLESTYLE") => CadObjectKind::TableStyle(TableStyleObject {
            name: read_str_from(frame.strings.as_mut(), &mut frame.main)?,
            description: read_str_from(frame.strings.as_mut(), &mut frame.main)?,
            flow_direction: frame.main.read_bs()?,
            flags: frame.main.read_bs()?,
            horz_margin: frame.main.read_bd()?,
            vert_margin: frame.main.read_bd()?,
            ..Default::default()
        }),
        (_, "MATERIAL") => CadObjectKind::Material(MaterialObject {
            name: read_str_from(frame.strings.as_mut(), &mut frame.main)?,
            description: read_str_from(frame.strings.as_mut(), &mut frame.main)?,
            ..Default::default()
        }),
        (_, "VISUALSTYLE") => CadObjectKind::VisualStyle(VisualStyleObject {
            description: read_str_from(frame.strings.as_mut(), &mut frame.main)?,
            style_type: frame.main.read_bs()?,
            ..Default::default()
        }),
        _ => {
            let mut refs = Vec::new();
            while frame.handles.remaining_bits() >= 8 {
                if let Ok((_, h)) = frame.handles.read_handle(obj_h) {
                    refs.push(h);
                } else {
                    break;
                }
            }
            CadObjectKind::ProxyObject(ProxyObjectData {
                class_id: ot,
                dxf_name: if dxf_name.is_empty() {
                    format!("DWG_OBJECT_{ot}")
                } else {
                    dxf_name
                },
                raw_dwg_bits: Some(frame.raw_payload.to_vec()),
                raw_dwg_bit_size: frame.obj_size_bits as u32,
                references: refs,
                ..Default::default()
            })
        }
    };

    Ok(CadObject { common, kind })
}

fn read_dictionary(
    frame: &mut ParsedObjectFrame<'_>,
    obj_h: Handle,
    ver: CadVersion,
) -> Result<DictionaryObject> {
    let count = (frame.main.read_bl_u32()? as usize).min(1_000_000);
    if ver == CadVersion::R14 {
        let _unk_r14 = frame.main.read_rc()?;
    }
    let duplicate_cloning = if ver >= CadVersion::R2000 {
        frame.main.read_bs_u16()?
    } else {
        1
    };
    let hard_owner = if ver >= CadVersion::R2000 {
        frame.main.read_rc()? != 0
    } else {
        false
    };
    let mut entries = IndexMap::with_capacity(count);
    for _ in 0..count {
        let key = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
        let val_h = if frame.handles.remaining_bits() >= 8 {
            frame.handles.read_handle(obj_h)?.1
        } else {
            Handle::NULL
        };
        entries.insert(key, val_h);
    }
    Ok(DictionaryObject {
        hard_owner,
        duplicate_cloning,
        entries,
    })
}

fn read_plot_settings(frame: &mut ParsedObjectFrame<'_>) -> Result<PlotSettingsObject> {
    let ver = frame.main.version;
    let page_setup_name = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
    let printer_name = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
    let flags = frame.main.read_bs()? as i32;
    let left_margin = frame.main.read_bd()?;
    let bottom_margin = frame.main.read_bd()?;
    let right_margin = frame.main.read_bd()?;
    let top_margin = frame.main.read_bd()?;
    let paper_width = frame.main.read_bd()?;
    let paper_height = frame.main.read_bd()?;
    let paper_size = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
    let plot_origin = frame.main.read_2bd()?;
    let paper_units = frame.main.read_bs()?;
    let plot_rotation = frame.main.read_bs()?;
    let plot_type = frame.main.read_bs()?;
    let window_min = frame.main.read_2bd()?;
    let window_max = frame.main.read_2bd()?;
    let plot_view_name = if ver <= CadVersion::R2000 {
        read_str_from(frame.strings.as_mut(), &mut frame.main)?
    } else {
        if frame.handles.remaining_bits() >= 8 {
            let _plot_view_h = frame.handles.read_handle(frame.handle)?;
        }
        String::new()
    };
    let scale_numerator = frame.main.read_bd()?;
    let scale_denominator = frame.main.read_bd()?;
    let current_style_sheet = read_str_from(frame.strings.as_mut(), &mut frame.main)?;
    let standard_scale_type = frame.main.read_bs()?;
    if ver >= CadVersion::R2004 {
        let _shade_plot_mode = frame.main.read_bs()?;
        let _shade_plot_res = frame.main.read_bs()?;
        let _shade_plot_dpi = frame.main.read_bs()?;
        let _paper_img_origin = frame.main.read_2bd()?;
    }
    Ok(PlotSettingsObject {
        page_setup_name,
        printer_name,
        paper_size,
        plot_view_name,
        left_margin,
        bottom_margin,
        right_margin,
        top_margin,
        paper_width,
        paper_height,
        plot_origin,
        window_min,
        window_max,
        scale_numerator,
        scale_denominator,
        flags,
        paper_units,
        plot_rotation,
        plot_type,
        current_style_sheet,
        standard_scale_type,
        ..Default::default()
    })
}

// ============================================================================
// Non-graphical Object Writers
// ============================================================================

/// Serializes any [`CadObject`] into `(ot, main, strings, handles)`.
pub fn write_non_graphical_object(
    obj: &CadObject,
    doc: &Document,
    version: CadVersion,
    cp: CodePage,
) -> (u16, BitWriter, BitWriter, BitWriter) {
    let mut w = BitWriter::new(version, cp);
    let mut ss = BitWriter::new(version, cp);
    let mut hw = BitWriter::new(version, cp);
    write_non_entity_header(
        obj.common.owner_handle,
        &obj.common.reactors,
        obj.common.xdic_handle,
        &mut w,
        &mut hw,
    );

    let mut ss_opt = if version.uses_string_stream_dwg() {
        Some(&mut ss)
    } else {
        None
    };
    let class_num = |name: &str| -> u16 {
        doc.classes
            .get_by_dxf_name(name)
            .map(|c| c.class_number)
            .unwrap_or(500)
    };

    let ot = match &obj.kind {
        CadObjectKind::Dictionary(d) => {
            write_dictionary_body(d, &mut w, ss_opt.as_deref_mut(), &mut hw);
            0x2A
        }
        CadObjectKind::DictionaryWithDefault(d) => {
            write_dictionary_body(&d.dictionary, &mut w, ss_opt.as_deref_mut(), &mut hw);
            hw.write_handle(4, d.default_handle);
            class_num("ACDBDICTIONARYWDFLT")
        }
        CadObjectKind::Placeholder => class_num("ACDBPLACEHOLDER"),
        CadObjectKind::XRecord(xr) => {
            let payload = encode_xrecord_entries(&xr.entries, version, cp);
            w.write_bl_u32(payload.len() as u32);
            if version >= CadVersion::R2000 {
                w.write_bs_u16(xr.duplicate_cloning);
            }
            w.write_bytes(&payload);
            class_num("XRECORD")
        }
        CadObjectKind::Layout(lay) => {
            write_plot_settings_body(&lay.plot_settings, &mut w, ss_opt.as_deref_mut(), &mut hw);
            write_str_to(ss_opt.as_deref_mut(), &mut w, &lay.name);
            w.write_bl(lay.tab_order);
            w.write_bs(lay.control_flags);
            w.write_3bd(lay.ucs_origin);
            w.write_2rd(lay.limmin);
            w.write_2rd(lay.limmax);
            w.write_3bd(lay.insbase);
            w.write_3bd(lay.ucs_xdir.to_point3());
            w.write_3bd(lay.ucs_ydir.to_point3());
            w.write_bd(lay.elevation);
            w.write_bs(lay.ucs_ortho_type);
            w.write_3bd(lay.extmin);
            w.write_3bd(lay.extmax);
            if version >= CadVersion::R2004 {
                w.write_bl_u32(0);
            }
            hw.write_handle(4, lay.block_record_handle);
            hw.write_handle(4, lay.last_viewport_handle);
            hw.write_handle(5, lay.base_ucs_handle);
            hw.write_handle(5, lay.ucs_handle);
            class_num("LAYOUT")
        }
        CadObjectKind::PlotSettings(ps) => {
            write_plot_settings_body(ps, &mut w, ss_opt.as_deref_mut(), &mut hw);
            class_num("PLOTSETTINGS")
        }
        CadObjectKind::MLineStyle(ml) => {
            write_str_to(ss_opt.as_deref_mut(), &mut w, &ml.name);
            write_str_to(ss_opt.as_deref_mut(), &mut w, &ml.description);
            w.write_bs(ml.flags);
            w.write_cmc(&ml.fill_color, ss_opt.as_deref_mut());
            w.write_bd(ml.start_angle);
            w.write_bd(ml.end_angle);
            w.write_rc(ml.elements.len() as u8);
            for el in &ml.elements {
                w.write_bd(el.offset);
                w.write_cmc(&el.color, ss_opt.as_deref_mut());
                if version >= CadVersion::R2018 {
                    hw.write_handle(5, Handle::NULL);
                } else {
                    w.write_bs(el.linetype_index);
                }
            }
            0x49
        }
        CadObjectKind::Group(g) => {
            write_str_to(ss_opt.as_deref_mut(), &mut w, &g.description);
            w.write_bs(i16::from(g.unnamed));
            w.write_bs(i16::from(g.selectable));
            w.write_bl_u32(g.entity_handles.len() as u32);
            for &eh in &g.entity_handles { hw.write_handle(4, eh); }
            0x48
        }
        CadObjectKind::DictionaryVar(dv) => {
            w.write_rc(dv.schema);
            write_str_to(ss_opt.as_deref_mut(), &mut w, &dv.value);
            class_num("DICTIONARYVAR")
        }
        CadObjectKind::SortEntsTable(se) => {
            hw.write_handle(4, se.block_handle);
            w.write_bl_u32(se.entries.len() as u32);
            for &(sh, eh) in &se.entries {
                w.write_handle(0, sh);
                hw.write_handle(4, eh);
            }
            class_num("SORTENTSTABLE")
        }
        CadObjectKind::ImageDef(id) => {
            w.write_bl(id.class_version);
            w.write_2rd(id.image_size);
            write_str_to(ss_opt.as_deref_mut(), &mut w, &id.file_path);
            w.write_bit(id.loaded);
            w.write_rc(id.resolution_units as u8);
            w.write_2rd(id.pixel_size);
            class_num("IMAGEDEF")
        }
        CadObjectKind::ImageDefReactor(ir) => {
            w.write_bl(ir.class_version);
            hw.write_handle(4, ir.image_handle);
            class_num("IMAGEDEF_REACTOR")
        }
        CadObjectKind::UnderlayDefinition(ud) => {
            write_str_to(ss_opt.as_deref_mut(), &mut w, &ud.file_path);
            write_str_to(ss_opt.as_deref_mut(), &mut w, &ud.item_name);
            match ud.kind {
                UnderlayKind::Pdf => class_num("PDFDEFINITION"),
                UnderlayKind::Dwf => class_num("DWFDEFINITION"),
                UnderlayKind::Dgn => class_num("DGNDEFINITION"),
            }
        }
        CadObjectKind::SpatialFilter(sf) => {
            w.write_bs_u16(sf.clip_points.len() as u16);
            for &p in &sf.clip_points { w.write_2rd(p); }
            class_num("SPATIAL_FILTER")
        }
        CadObjectKind::Scale(sc) => {
            write_str_to(ss_opt.as_deref_mut(), &mut w, &sc.name);
            w.write_bd(sc.paper_units);
            w.write_bd(sc.drawing_units);
            w.write_bit(sc.is_unit_scale);
            class_num("SCALE")
        }
        CadObjectKind::MLeaderStyle(ms) => {
            write_str_to(ss_opt.as_deref_mut(), &mut w, &ms.name);
            w.write_bs(ms.content_type);
            w.write_bs(ms.leader_type);
            w.write_bd(ms.arrow_size);
            w.write_bd(ms.text_height);
            w.write_bd(ms.dogleg_length);
            w.write_bd(ms.scale);
            class_num("MLEADERSTYLE")
        }
        CadObjectKind::TableStyle(ts) => {
            write_str_to(ss_opt.as_deref_mut(), &mut w, &ts.name);
            write_str_to(ss_opt.as_deref_mut(), &mut w, &ts.description);
            w.write_bs(ts.flow_direction);
            w.write_bs(ts.flags);
            w.write_bd(ts.horz_margin);
            w.write_bd(ts.vert_margin);
            class_num("TABLESTYLE")
        }
        CadObjectKind::Material(mat) => {
            write_str_to(ss_opt.as_deref_mut(), &mut w, &mat.name);
            write_str_to(ss_opt.as_deref_mut(), &mut w, &mat.description);
            class_num("MATERIAL")
        }
        CadObjectKind::VisualStyle(vs) => {
            write_str_to(ss_opt.as_deref_mut(), &mut w, &vs.description);
            w.write_bs(vs.style_type);
            class_num("VISUALSTYLE")
        }
        CadObjectKind::ProxyObject(p) => {
            for &rh in &p.references { hw.write_handle(4, rh); }
            if p.class_id >= 500 { p.class_id } else { 0x1F3 }
        }
    };

    let _ = ss_opt;
    (ot, w, ss, hw)
}

fn write_dictionary_body(
    d: &DictionaryObject,
    w: &mut BitWriter,
    mut ss: Option<&mut BitWriter>,
    hw: &mut BitWriter,
) {
    w.write_bl_u32(d.entries.len() as u32);
    if w.version == CadVersion::R14 {
        w.write_rc(0);
    }
    if w.version >= CadVersion::R2000 {
        w.write_bs_u16(d.duplicate_cloning);
        w.write_rc(u8::from(d.hard_owner));
    }
    let kind_code = if d.hard_owner { 3 } else { 2 };
    for (k, &h) in &d.entries {
        write_str_to(ss.as_deref_mut(), w, k);
        hw.write_handle(kind_code, h);
    }
}

fn write_plot_settings_body(
    ps: &PlotSettingsObject,
    w: &mut BitWriter,
    mut ss: Option<&mut BitWriter>,
    hw: &mut BitWriter,
) {
    write_str_to(ss.as_deref_mut(), w, &ps.page_setup_name);
    write_str_to(ss.as_deref_mut(), w, &ps.printer_name);
    w.write_bs(ps.flags as i16);
    w.write_bd(ps.left_margin);
    w.write_bd(ps.bottom_margin);
    w.write_bd(ps.right_margin);
    w.write_bd(ps.top_margin);
    w.write_bd(ps.paper_width);
    w.write_bd(ps.paper_height);
    write_str_to(ss.as_deref_mut(), w, &ps.paper_size);
    w.write_2bd(ps.plot_origin);
    w.write_bs(ps.paper_units);
    w.write_bs(ps.plot_rotation);
    w.write_bs(ps.plot_type);
    w.write_2bd(ps.window_min);
    w.write_2bd(ps.window_max);
    if w.version <= CadVersion::R2000 {
        write_str_to(ss.as_deref_mut(), w, &ps.plot_view_name);
    } else {
        hw.write_handle(5, Handle::NULL);
    }
    w.write_bd(ps.scale_numerator);
    w.write_bd(ps.scale_denominator);
    write_str_to(ss, w, &ps.current_style_sheet);
    w.write_bs(ps.standard_scale_type);
    if w.version >= CadVersion::R2004 {
        w.write_bs(0);
        w.write_bs(0);
        w.write_bs(300);
        w.write_2bd(crust_core::math::Point2::ZERO);
    }
}

fn encode_xrecord_entries(entries: &[GroupPair], version: CadVersion, codepage: CodePage) -> Vec<u8> {
    let mut out = Vec::new();
    for pair in entries {
        out.extend_from_slice(&(pair.code as i16).to_le_bytes());
        match &pair.value {
            DxfValue::String(s) => {
                if version >= CadVersion::R2007 {
                    let units: Vec<u16> = s.encode_utf16().collect();
                    out.extend_from_slice(&(units.len().min(u16::MAX as usize) as u16).to_le_bytes());
                    for u in units.into_iter().take(u16::MAX as usize) {
                        out.extend_from_slice(&u.to_le_bytes());
                    }
                } else {
                    let encoded = codepage.encode_str(s, true);
                    let len = encoded.len().min(255);
                    out.push(len as u8);
                    out.extend_from_slice(&(codepage as u16).to_le_bytes());
                    out.extend_from_slice(&encoded[..len]);
                }
            }
            DxfValue::Real(v) => out.extend_from_slice(&v.to_le_bytes()),
            DxfValue::Int16(v) => out.extend_from_slice(&v.to_le_bytes()),
            DxfValue::Int32(v) => out.extend_from_slice(&v.to_le_bytes()),
            DxfValue::Int64(v) => out.extend_from_slice(&v.to_le_bytes()),
            DxfValue::Bool(b) => out.push(u8::from(*b)),
            DxfValue::Handle(h) => out.extend_from_slice(&h.0.to_be_bytes()),
            DxfValue::Binary(b) => {
                let len = b.len().min(255);
                out.push(len as u8);
                out.extend_from_slice(&b[..len]);
            }
        }
    }
    out
}

fn decode_xrecord_entries(raw: &[u8], version: CadVersion, codepage: CodePage) -> Vec<GroupPair> {
    if raw.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 2 <= raw.len() {
        let code = i32::from(i16::from_le_bytes([raw[pos], raw[pos + 1]]));
        pos += 2;
        match code {
            0..=9 | 100..=105 | 300..=309 | 410..=419 | 430..=439 | 470..=479 | 999..=1003 | 1005..=1009 => {
                if version >= CadVersion::R2007 {
                    if pos + 2 > raw.len() {
                        return fallback_xrecord(raw);
                    }
                    let char_len = usize::from(u16::from_le_bytes([raw[pos], raw[pos + 1]]));
                    pos += 2;
                    if pos + char_len * 2 > raw.len() {
                        return fallback_xrecord(raw);
                    }
                    let mut units = Vec::with_capacity(char_len);
                    for _ in 0..char_len {
                        units.push(u16::from_le_bytes([raw[pos], raw[pos + 1]]));
                        pos += 2;
                    }
                    out.push(GroupPair::new(code, DxfValue::String(String::from_utf16_lossy(&units))));
                } else {
                    if pos + 3 > raw.len() {
                        return fallback_xrecord(raw);
                    }
                    let len = usize::from(raw[pos]);
                    let _cp = u16::from_le_bytes([raw[pos + 1], raw[pos + 2]]);
                    pos += 3;
                    if pos + len > raw.len() {
                        return fallback_xrecord(raw);
                    }
                    let s = codepage.decode_bytes(&raw[pos..pos + len]);
                    pos += len;
                    out.push(GroupPair::new(code, DxfValue::String(s)));
                }
            }
            10..=59 | 110..=149 | 210..=239 | 460..=469 | 1010..=1059 => {
                if pos + 8 > raw.len() {
                    return fallback_xrecord(raw);
                }
                let val = f64::from_le_bytes(raw[pos..pos + 8].try_into().unwrap());
                pos += 8;
                out.push(GroupPair::new(code, DxfValue::Real(val)));
            }
            60..=79 | 170..=179 | 270..=289 | 370..=389 | 400..=409 | 1060..=1070 => {
                if pos + 2 > raw.len() {
                    return fallback_xrecord(raw);
                }
                let val = i16::from_le_bytes([raw[pos], raw[pos + 1]]);
                pos += 2;
                out.push(GroupPair::new(code, DxfValue::Int16(val)));
            }
            90..=99 | 420..=429 | 440..=449 | 450..=459 | 1071 => {
                if pos + 4 > raw.len() {
                    return fallback_xrecord(raw);
                }
                let val = i32::from_le_bytes(raw[pos..pos + 4].try_into().unwrap());
                pos += 4;
                out.push(GroupPair::new(code, DxfValue::Int32(val)));
            }
            160..=169 => {
                if pos + 8 > raw.len() {
                    return fallback_xrecord(raw);
                }
                let val = i64::from_le_bytes(raw[pos..pos + 8].try_into().unwrap());
                pos += 8;
                out.push(GroupPair::new(code, DxfValue::Int64(val)));
            }
            290..=299 => {
                if pos >= raw.len() {
                    return fallback_xrecord(raw);
                }
                let val = raw[pos] != 0;
                pos += 1;
                out.push(GroupPair::new(code, DxfValue::Bool(val)));
            }
            310..=319 | 1004 => {
                if pos >= raw.len() {
                    return fallback_xrecord(raw);
                }
                let len = usize::from(raw[pos]);
                pos += 1;
                if pos + len > raw.len() {
                    return fallback_xrecord(raw);
                }
                out.push(GroupPair::new(code, DxfValue::Binary(raw[pos..pos + len].to_vec())));
                pos += len;
            }
            320..=369 | 390..=399 | 480..=489 => {
                if pos + 8 > raw.len() {
                    return fallback_xrecord(raw);
                }
                let val = u64::from_be_bytes(raw[pos..pos + 8].try_into().unwrap());
                pos += 8;
                out.push(GroupPair::new(code, DxfValue::Handle(Handle(val))));
            }
            _ => return fallback_xrecord(raw),
        }
    }
    if pos != raw.len() {
        return fallback_xrecord(raw);
    }
    out
}

fn fallback_xrecord(raw: &[u8]) -> Vec<GroupPair> {
    vec![GroupPair::new(310, DxfValue::Binary(raw.to_vec()))]
}
