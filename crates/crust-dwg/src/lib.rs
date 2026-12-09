//! Binary DWG reader and writer for AutoCAD `R13` (`AC1012`) through `R2018` (`AC1032`).

pub mod bitstream;
pub mod container;
pub mod container_r13_r15;
pub mod container_r2004;
pub mod container_r2007;
pub mod crc;
pub mod lz77_r18;
pub mod lz77_r21;
pub mod objects_common;
pub mod objects_entities;
pub mod objects_non_graphical;
pub mod objects_tables;
pub mod reed_solomon;
pub mod sections;
pub mod security;

pub use container::{detect_dwg_version, pack_dwg, unpack_dwg, DwgContainer};

use crate::bitstream::{write_str_to, BitWriter};
use crate::objects_common::{build_object_record, parse_object_frame, peek_object_type, write_entity_common};
use crate::objects_entities::{is_entity_type, read_dwg_entity, write_dwg_entity, ParsedDwgItem};
use crate::objects_non_graphical::{read_non_graphical_object, write_non_graphical_object};
use crate::objects_tables::{
    read_table_control, read_table_record, write_appid_record, write_block_record,
    write_dimstyle_record, write_layer_record, write_ltype_record, write_style_record,
    write_table_control, write_ucs_record, write_view_record, write_vport_record,
};
use crust_core::codepage::CodePage;
use crust_core::entities::{
    AttribEntity, Entity, EntityCommon, EntityKind, PolylineVertex2D, PolyfaceFace,
};
use crust_core::error::{CadError, Diagnostic, ReadMode, ReadOptions, ReadResult, Result};
use crust_core::handle::Handle;
use crust_core::math::Point3;
use crust_core::style::Color;
use crust_core::tables::{BlockRecord, DimStyle, Linetype, TextStyle, Vport};
use crust_core::version::CadVersion;
use crust_core::xdata::ExtendedData;
use crust_core::Document;
use std::collections::{BTreeMap, HashMap, HashSet};

#[inline]
fn is_table_control_type(ot: u16) -> bool {
    matches!(
        ot,
        0x30 | 0x32 | 0x34 | 0x38 | 0x3C | 0x3E | 0x40 | 0x42 | 0x44 | 0x46
    )
}

#[inline]
fn is_table_record_type(ot: u16) -> bool {
    matches!(
        ot,
        0x31 | 0x33 | 0x35 | 0x39 | 0x3D | 0x3F | 0x41 | 0x43 | 0x45 | 0x47
    )
}

/// Inspects a binary DWG file's header, sections, and container diagnostics without full object decoding.
pub fn inspect_dwg_containers(bytes: &[u8], opts: &ReadOptions) -> Result<DwgContainer> {
    unpack_dwg(bytes, opts)
}

/// Decodes a binary DWG file (`R13` through `R2018`) into a [`Document`] plus diagnostics.
pub fn read_dwg(bytes: &[u8], opts: &ReadOptions) -> Result<ReadResult> {
    let container = unpack_dwg(bytes, opts)?;
    let ver = container.version;
    let cp = container.codepage;

    let mut doc = Document::empty_raw(ver);
    doc.header.maintenance_version = container.maintenance_version;
    doc.header.codepage = cp;
    let mut diagnostics = container.diagnostics.clone();

    let hdr_bytes = container.section("AcDb:Header").ok_or_else(|| {
        CadError::CorruptData("missing required AcDb:Header section in DWG".to_string())
    })?;
    sections::read_header_section(hdr_bytes, &mut doc)?;

    if let Some(cls_bytes) = container.section("AcDb:Classes") {
        if let Err(e) = sections::read_classes_section(cls_bytes, &mut doc) {
            if opts.mode == ReadMode::Strict {
                return Err(e);
            }
            diagnostics.push(Diagnostic::warning(
                "DWG_CLASSES_WARN",
                format!("AcDb:Classes decode warning: {e}"),
            ));
        }
    }

    if let Some(sum_bytes) = container.section("AcDb:SummaryInfo") {
        let _ = sections::read_summary_info(sum_bytes, &mut doc);
    }
    if let Some(prev_bytes) = container.section("AcDb:Preview") {
        sections::read_preview_section(prev_bytes, &mut doc.preview);
    }
    if let Some(acds_bytes) = container.section("AcDb:AcDsPrototype_1b") {
        sections::read_acds_prototype(acds_bytes, &mut doc);
    }

    let handle_map = if let Some(hdl_bytes) = container.section("AcDb:Handles") {
        sections::read_handles_section(hdl_bytes, opts.mode, &mut diagnostics)?
    } else {
        BTreeMap::new()
    };

    if handle_map.len() > opts.max_objects {
        return Err(CadError::LimitExceeded(format!(
            "DWG object count {} exceeds limit {}",
            handle_map.len(),
            opts.max_objects
        )));
    }

    let obj_data = if !ver.is_r2004_or_later() {
        container
            .section("AcDb:RawFile")
            .or_else(|| container.section("AcDb:AcDbObjects"))
            .unwrap_or(&[])
    } else {
        container.section("AcDb:AcDbObjects").unwrap_or(&[])
    };

    // Sort object records by byte offset to preserve deterministic drawing order.
    let mut ordered_entries: Vec<(u64, Handle)> =
        handle_map.iter().map(|(&h, &off)| (off, h)).collect();
    ordered_entries.sort_unstable();

    let mut non_table_entries: Vec<(u64, Handle)> = Vec::new();

    // Pass 1: Decode symbol table controls & table records first so APPID/LAYER/STYLE/BLOCK
    // lookup succeeds for EED and entity cross-references in Pass 2.
    for &(off_u64, h) in &ordered_entries {
        if off_u64 as usize >= obj_data.len() {
            let msg = format!(
                "handle {} offset {off_u64:#x} exceeds object space ({} bytes)",
                h.to_hex(),
                obj_data.len()
            );
            if opts.mode == ReadMode::Strict {
                return Err(CadError::CorruptData(msg));
            }
            diagnostics.push(Diagnostic::warning("DWG_OBJ_OOB", msg));
            continue;
        }
        let off = off_u64 as usize;
        let ot = match peek_object_type(obj_data, off, ver, cp) {
            Ok(t) => t,
            Err(e) => {
                if opts.mode == ReadMode::Strict {
                    return Err(e);
                }
                diagnostics.push(Diagnostic::warning(
                    "DWG_OBJ_PEEK",
                    format!("handle {} skipped: {e}", h.to_hex()),
                ));
                continue;
            }
        };

        if is_table_control_type(ot) || is_table_record_type(ot) {
            let frame_res = parse_object_frame(
                obj_data,
                off,
                ver,
                cp,
                &doc,
                &|_| false,
                opts.mode,
                &mut diagnostics,
            );
            let mut frame = match frame_res {
                Ok(f) => f,
                Err(e) => {
                    if opts.mode == ReadMode::Strict {
                        return Err(e);
                    }
                    diagnostics.push(Diagnostic::warning(
                        "DWG_TABLE_FRAME",
                        format!("table handle {} failed: {e}", h.to_hex()),
                    ));
                    continue;
                }
            };
            doc.handles.observe(frame.handle);
            let dec_res = if is_table_control_type(ot) {
                read_table_control(&mut frame, &mut doc)
            } else {
                read_table_record(&mut frame, &mut doc)
            };
            if let Err(e) = dec_res {
                if opts.mode == ReadMode::Strict {
                    return Err(e);
                }
                diagnostics.push(Diagnostic::warning(
                    "DWG_TABLE_DECODE",
                    format!("table object {} decode error: {e}", h.to_hex()),
                ));
            }
        } else {
            non_table_entries.push((off_u64, h));
        }
    }

    // Pass 2: Decode graphical entities and non-graphical objects.
    let mut parsed_items: Vec<ParsedDwgItem> = Vec::with_capacity(non_table_entries.len());
    for (off_u64, h) in non_table_entries {
        let off = off_u64 as usize;
        let frame_res = parse_object_frame(
            obj_data,
            off,
            ver,
            cp,
            &doc,
            &|ot| is_entity_type(ot, &doc),
            opts.mode,
            &mut diagnostics,
        );
        let mut frame = match frame_res {
            Ok(f) => f,
            Err(e) => {
                if opts.mode == ReadMode::Strict {
                    return Err(e);
                }
                diagnostics.push(Diagnostic::warning(
                    "DWG_OBJ_FRAME",
                    format!("object {} frame failed: {e}", h.to_hex()),
                ));
                continue;
            }
        };
        doc.handles.observe(frame.handle);
        if is_entity_type(frame.obj_type, &doc) {
            match read_dwg_entity(&mut frame, &doc) {
                Ok(item) => parsed_items.push(item),
                Err(e) => {
                    if opts.mode == ReadMode::Strict {
                        return Err(e);
                    }
                    let dxf_name = doc
                        .classes
                        .get_by_number(frame.obj_type)
                        .map(|c| c.dxf_name.as_str())
                        .unwrap_or("");
                    diagnostics.push(Diagnostic::warning(
                        "DWG_ENT_DECODE",
                        format!(
                            "entity {} (type=0x{:X}, class='{}') decode warning: {e}",
                            h.to_hex(),
                            frame.obj_type,
                            dxf_name
                        ),
                    ));
                }
            }
        } else {
            match read_non_graphical_object(&mut frame, &doc) {
                Ok(obj) => {
                    doc.insert_object(obj);
                }
                Err(e) => {
                    if opts.mode == ReadMode::Strict {
                        return Err(e);
                    }
                    diagnostics.push(Diagnostic::warning(
                        "DWG_NONGFX_DECODE",
                        format!("object {} decode warning: {e}", h.to_hex()),
                    ));
                }
            }
        }
    }

    // Pass 3: Reassemble compound entities (`Polyline2D`/`3D`/Meshes + `VERTEX`, `Insert` + `ATTRIB`,
    // `BLOCK` + `ENDBLK`) and resolve table names from handles.
    let mut block_begins: HashMap<Handle, (Handle, String)> = HashMap::new();
    let mut block_ends: HashMap<Handle, Handle> = HashMap::new();
    let mut v2d_map: HashMap<Handle, Vec<PolylineVertex2D>> = HashMap::new();
    let mut v3d_map: HashMap<Handle, Vec<(Handle, Point3)>> = HashMap::new();
    let mut vface_map: HashMap<Handle, Vec<PolyfaceFace>> = HashMap::new();
    let mut seqend_map: HashMap<Handle, Handle> = HashMap::new();
    let mut attrib_map: HashMap<Handle, Vec<AttribEntity>> = HashMap::new();
    let mut insert_handles: HashSet<Handle> = HashSet::new();

    for item in &parsed_items {
        if let ParsedDwgItem::Entity(e) = item {
            if matches!(e.kind, EntityKind::Insert(_)) {
                insert_handles.insert(e.common.handle);
            }
        }
    }

    let mut top_entities: Vec<Entity> = Vec::with_capacity(parsed_items.len());
    for item in parsed_items {
        match item {
            ParsedDwgItem::BlockBegin {
                handle,
                owner,
                name,
            } => {
                block_begins.insert(owner, (handle, name));
            }
            ParsedDwgItem::Endblk { handle, owner } => {
                block_ends.insert(owner, handle);
            }
            ParsedDwgItem::Seqend { handle, owner } => {
                seqend_map.insert(owner, handle);
            }
            ParsedDwgItem::Vertex2D { owner, vertex } => {
                v2d_map.entry(owner).or_default().push(vertex);
            }
            ParsedDwgItem::Vertex3D {
                owner,
                handle,
                position,
            } => {
                v3d_map.entry(owner).or_default().push((handle, position));
            }
            ParsedDwgItem::VertexFace { owner, face } => {
                vface_map.entry(owner).or_default().push(face);
            }
            ParsedDwgItem::Entity(e) => {
                if let EntityKind::Attrib(attr) = e.kind {
                    if insert_handles.contains(&e.common.owner_handle) {
                        attrib_map
                            .entry(e.common.owner_handle)
                            .or_default()
                            .push(attr);
                    } else {
                        top_entities.push(Entity {
                            common: e.common,
                            kind: EntityKind::Attrib(attr),
                        });
                    }
                } else {
                    top_entities.push(*e);
                }
            }
        }
    }

    for blk in doc.blocks.iter_mut() {
        if blk.block_begin_handle.is_null() {
            if let Some((bh, name)) = block_begins.get(&blk.handle) {
                blk.block_begin_handle = *bh;
                if !name.is_empty()
                    && (blk.name.is_empty()
                        || (blk.name.starts_with('*')
                            && !blk.name.eq_ignore_ascii_case("*Model_Space")
                            && !blk.name.eq_ignore_ascii_case("*Paper_Space")))
                {
                    blk.name = name.clone();
                }
            }
        }
        if blk.endblk_handle.is_null() {
            if let Some(&eh) = block_ends.get(&blk.handle) {
                blk.endblk_handle = eh;
            }
        }
    }

    ensure_min_required_tables(&mut doc);
    let ms_h = doc
        .blocks
        .get_by_name("*Model_Space")
        .map(|b| b.handle)
        .unwrap_or(Handle::NULL);
    let ps_h = doc
        .blocks
        .get_by_name("*Paper_Space")
        .map(|b| b.handle)
        .unwrap_or(Handle::NULL);

    // Map declared R2004+ BlockRecord entity membership before inserting entities.
    let mut ent_to_blk: HashMap<Handle, Handle> = HashMap::new();
    for blk in doc.blocks.iter() {
        for &eh in &blk.entity_handles {
            ent_to_blk.insert(eh, blk.handle);
        }
    }

    for mut ent in top_entities {
        let eh = ent.common.handle;

        // Attach child sub-entities onto compound entities
        match &mut ent.kind {
            EntityKind::Polyline2D(p2) => {
                if let Some(vs) = v2d_map.remove(&eh) {
                    p2.vertices = vs;
                }
                if let Some(sh) = seqend_map.remove(&eh) {
                    p2.seqend_handle = sh;
                }
            }
            EntityKind::Polyline3D(p3) => {
                if let Some(vs) = v3d_map.remove(&eh) {
                    p3.vertex_handles = vs.iter().map(|(h, _)| *h).collect();
                    p3.vertices = vs.into_iter().map(|(_, p)| p).collect();
                }
                if let Some(sh) = seqend_map.remove(&eh) {
                    p3.seqend_handle = sh;
                }
            }
            EntityKind::PolygonMesh(pm) => {
                if let Some(vs) = v3d_map.remove(&eh) {
                    pm.vertex_handles = vs.iter().map(|(h, _)| *h).collect();
                    pm.vertices = vs.into_iter().map(|(_, p)| p).collect();
                }
                if let Some(sh) = seqend_map.remove(&eh) {
                    pm.seqend_handle = sh;
                }
            }
            EntityKind::PolyfaceMesh(pf) => {
                if let Some(vs) = v3d_map.remove(&eh) {
                    pf.vertex_handles = vs.iter().map(|(h, _)| *h).collect();
                    pf.vertices = vs.into_iter().map(|(_, p)| p).collect();
                }
                if let Some(fs) = vface_map.remove(&eh) {
                    pf.faces = fs;
                }
                if let Some(sh) = seqend_map.remove(&eh) {
                    pf.seqend_handle = sh;
                }
            }
            EntityKind::Insert(ins) => {
                if let Some(mut attrs) = attrib_map.remove(&eh) {
                    for attr in &mut attrs {
                        if let Some(sty) = doc.text_styles.get(attr.attr.style_handle) {
                            attr.attr.style_name = sty.name.clone();
                        }
                    }
                    ins.attribs = attrs;
                }
                if ins.seqend_handle.is_null() {
                    if let Some(sh) = seqend_map.remove(&eh) {
                        ins.seqend_handle = sh;
                    }
                }
                if let Some(blk) = doc.blocks.get(ins.block_handle) {
                    ins.block_name = blk.name.clone();
                }
            }
            _ => {}
        }

        resolve_entity_names(&mut ent, &doc);

        let owner_blk = if let Some(&bh) = ent_to_blk.get(&eh) {
            bh
        } else if !ent.common.owner_handle.is_null() && doc.blocks.get(ent.common.owner_handle).is_some()
        {
            ent.common.owner_handle
        } else if ent.common.in_paperspace {
            ps_h
        } else {
            ms_h
        };
        if owner_blk == ps_h {
            ent.common.in_paperspace = true;
        }
        ent.common.owner_handle = owner_blk;
        doc.insert_entity_raw(ent, owner_blk);
    }

    // Resolve Header symbolic names from decoded handles
    if let Some(lay) = doc.layers.get(doc.header.clayer_handle) {
        doc.header.clayer_name = lay.name.clone();
    }
    if let Some(lt) = doc.linetypes.get(doc.header.celtype_handle) {
        doc.header.celtype_name = lt.name.clone();
    }
    if let Some(sty) = doc.text_styles.get(doc.header.textstyle_handle) {
        doc.header.textstyle_name = sty.name.clone();
    }
    if let Some(ds) = doc.dim_styles.get(doc.header.dimstyle_handle) {
        doc.header.dimstyle_name = ds.name.clone();
    }

    doc.handles.observe(doc.header.handseed);
    doc.sync_handseed();

    Ok(ReadResult {
        document: doc,
        diagnostics,
    })
}

fn ensure_min_required_tables(doc: &mut Document) {
    if doc.blocks.handle.is_null() {
        doc.blocks.handle = doc.handles.alloc();
    } else {
        doc.handles.observe(doc.blocks.handle);
    }
    if doc.layers.handle.is_null() {
        doc.layers.handle = doc.handles.alloc();
    } else {
        doc.handles.observe(doc.layers.handle);
    }
    if doc.text_styles.handle.is_null() {
        doc.text_styles.handle = doc.handles.alloc();
    } else {
        doc.handles.observe(doc.text_styles.handle);
    }
    if doc.linetypes.handle.is_null() {
        doc.linetypes.handle = doc.handles.alloc();
    } else {
        doc.handles.observe(doc.linetypes.handle);
    }
    if doc.views.handle.is_null() {
        doc.views.handle = doc.handles.alloc();
    } else {
        doc.handles.observe(doc.views.handle);
    }
    if doc.ucs_table.handle.is_null() {
        doc.ucs_table.handle = doc.handles.alloc();
    } else {
        doc.handles.observe(doc.ucs_table.handle);
    }
    if doc.vports.handle.is_null() {
        doc.vports.handle = doc.handles.alloc();
    } else {
        doc.handles.observe(doc.vports.handle);
    }
    if doc.app_ids.handle.is_null() {
        doc.app_ids.handle = doc.handles.alloc();
    } else {
        doc.handles.observe(doc.app_ids.handle);
    }
    if doc.dim_styles.handle.is_null() {
        doc.dim_styles.handle = doc.handles.alloc();
    } else {
        doc.handles.observe(doc.dim_styles.handle);
    }

    doc.ensure_app_id("ACAD");
    doc.ensure_layer("0", Color::WHITE);
    doc.ensure_block("*Model_Space", Point3::ZERO);
    doc.ensure_block("*Paper_Space", Point3::ZERO);

    if doc.linetypes.get_by_name("BYBLOCK").is_none() {
        let h = doc.handles.alloc();
        doc.add_linetype(Linetype {
            handle: h,
            owner_handle: doc.linetypes.handle,
            name: "BYBLOCK".to_string(),
            ..Default::default()
        });
    }
    if doc.linetypes.get_by_name("BYLAYER").is_none() {
        let h = doc.handles.alloc();
        doc.add_linetype(Linetype {
            handle: h,
            owner_handle: doc.linetypes.handle,
            name: "BYLAYER".to_string(),
            ..Default::default()
        });
    }
    if doc.linetypes.get_by_name("CONTINUOUS").is_none() {
        let h = doc.handles.alloc();
        doc.add_linetype(Linetype {
            handle: h,
            owner_handle: doc.linetypes.handle,
            name: "CONTINUOUS".to_string(),
            description: "Solid line".to_string(),
            ..Default::default()
        });
    }
    if doc.text_styles.get_by_name("STANDARD").is_none() {
        let h = doc.handles.alloc();
        doc.add_text_style(TextStyle {
            handle: h,
            owner_handle: doc.text_styles.handle,
            name: "STANDARD".to_string(),
            font_file: "txt".to_string(),
            ..Default::default()
        });
    }
    if doc.vports.get_by_name("*Active").is_none() {
        let h = doc.handles.alloc();
        doc.vports.insert(Vport {
            handle: h,
            owner_handle: doc.vports.handle,
            name: "*Active".to_string(),
            ..Default::default()
        });
    }
    if doc.dim_styles.get_by_name("STANDARD").is_none() {
        let h = doc.handles.alloc();
        doc.dim_styles.insert(DimStyle {
            handle: h,
            owner_handle: doc.dim_styles.handle,
            name: "STANDARD".to_string(),
            ..Default::default()
        });
    }
    if doc.root_dictionary_handle.is_null() {
        doc.root_dictionary_handle = doc.handles.alloc();
    } else {
        doc.handles.observe(doc.root_dictionary_handle);
    }
}

fn resolve_entity_names(ent: &mut Entity, doc: &Document) {
    if let Some(lay) = doc.layers.get(ent.common.layer_handle) {
        ent.common.layer = lay.name.clone();
    }
    if !ent.common.linetype_handle.is_null() {
        if let Some(lt) = doc.linetypes.get(ent.common.linetype_handle) {
            ent.common.linetype = lt.name.clone();
        }
    }
    match &mut ent.kind {
        EntityKind::Text(t) => {
            if let Some(sty) = doc.text_styles.get(t.style_handle) {
                t.style_name = sty.name.clone();
            }
        }
        EntityKind::MText(m) => {
            if let Some(sty) = doc.text_styles.get(m.style_handle) {
                m.style_name = sty.name.clone();
            }
        }
        EntityKind::Attdef(a) => {
            if let Some(sty) = doc.text_styles.get(a.attr.style_handle) {
                a.attr.style_name = sty.name.clone();
            }
        }
        EntityKind::Attrib(a) => {
            if let Some(sty) = doc.text_styles.get(a.attr.style_handle) {
                a.attr.style_name = sty.name.clone();
            }
        }
        EntityKind::Dimension(d) => {
            if let Some(ds) = doc.dim_styles.get(d.common.style_handle) {
                d.common.style_name = ds.name.clone();
            }
            if let Some(blk) = doc.blocks.get(d.common.block_handle) {
                d.common.block_name = blk.name.clone();
            }
        }
        EntityKind::Leader(l) => {
            if let Some(ds) = doc.dim_styles.get(l.style_handle) {
                l.style_name = ds.name.clone();
            }
        }
        _ => {}
    }
}

/// Writes `doc` as a binary DWG byte vector using `doc.version()`.
pub fn write_dwg(doc: &Document) -> Result<Vec<u8>> {
    write_dwg_internal(doc, doc.version(), None)
}

/// Writes `doc` as a binary DWG byte vector targeting `version`.
pub fn write_dwg_version(doc: &Document, version: CadVersion) -> Result<Vec<u8>> {
    write_dwg_internal(doc, version, None)
}

/// Writes `doc` as an RC4-encrypted DWG file targeting `version` (`R2004+` or `R2007+`).
pub fn write_dwg_encrypted(doc: &Document, version: CadVersion, password: &str) -> Result<Vec<u8>> {
    write_dwg_internal(doc, version, Some(password))
}

fn write_dwg_internal(
    doc: &Document,
    version: CadVersion,
    password: Option<&str>,
) -> Result<Vec<u8>> {
    if !CadVersion::ALL_DWG.contains(&version) {
        return Err(CadError::UnsupportedVersion(format!(
            "DWG writing is supported for R13-R2018, not {:?}",
            version
        )));
    }

    let mut wdoc = doc.clone();
    wdoc.header.version = version;
    wdoc.header.maintenance_version = version.default_maintenance_version();
    if version >= CadVersion::R2007 {
        wdoc.header.codepage = CodePage::Utf8;
    } else if wdoc.header.codepage == CodePage::Utf8 {
        wdoc.header.codepage = CodePage::Ansi1252;
    }
    wdoc.classes.register_common_classes();

    // Observe all existing handles first so new allocations never collide.
    observe_all_doc_handles(&mut wdoc);
    ensure_min_required_tables(&mut wdoc);
    collect_and_register_xdata_apps(&mut wdoc);
    prepare_doc_handles_for_write(&mut wdoc);

    let cp = wdoc.header.codepage;
    let app_lookup: HashMap<String, Handle> = wdoc
        .app_ids
        .iter()
        .map(|a| (a.name.to_ascii_uppercase(), a.handle))
        .collect();

    let mut objects_buf = Vec::with_capacity(64 * 1024);
    let mut handle_offsets: BTreeMap<Handle, u64> = BTreeMap::new();

    // Emit 9 Symbol Table Control headers
    let ms_ctrl_h = wdoc.blocks.get_by_name("*Model_Space").map(|b| b.handle);
    let ps_ctrl_h = wdoc.blocks.get_by_name("*Paper_Space").map(|b| b.handle);
    {
        let blk_handles = wdoc.blocks.handles();
        let (wm, hw) = write_table_control(
            wdoc.blocks.handle,
            wdoc.blocks.owner_handle,
            &blk_handles,
            ms_ctrl_h.zip(ps_ctrl_h),
            version,
            cp,
        );
        let rec = build_object_record(
            version,
            cp,
            0x30,
            wdoc.blocks.handle,
            &wdoc.blocks.xdata,
            None,
            false,
            &app_lookup,
            &wm,
            None,
            &hw,
        );
        handle_offsets.insert(wdoc.blocks.handle, objects_buf.len() as u64);
        objects_buf.extend_from_slice(&rec);
    }
    emit_simple_control(0x32, &wdoc.layers, version, cp, &app_lookup, &mut objects_buf, &mut handle_offsets);
    emit_simple_control(0x34, &wdoc.text_styles, version, cp, &app_lookup, &mut objects_buf, &mut handle_offsets);

    let byblock_h = wdoc.linetypes.get_by_name("BYBLOCK").map(|l| l.handle);
    let bylayer_h = wdoc.linetypes.get_by_name("BYLAYER").map(|l| l.handle);
    let bb_bl = bylayer_h.zip(byblock_h);
    {
        let rec_handles = wdoc.linetypes.handles();
        let (wm, hw) = write_table_control(
            wdoc.linetypes.handle,
            wdoc.linetypes.owner_handle,
            &rec_handles,
            bb_bl,
            version,
            cp,
        );
        let rec = build_object_record(
            version,
            cp,
            0x38,
            wdoc.linetypes.handle,
            &wdoc.linetypes.xdata,
            None,
            false,
            &app_lookup,
            &wm,
            None,
            &hw,
        );
        handle_offsets.insert(wdoc.linetypes.handle, objects_buf.len() as u64);
        objects_buf.extend_from_slice(&rec);
    }

    emit_simple_control(0x3C, &wdoc.views, version, cp, &app_lookup, &mut objects_buf, &mut handle_offsets);
    emit_simple_control(0x3E, &wdoc.ucs_table, version, cp, &app_lookup, &mut objects_buf, &mut handle_offsets);
    emit_simple_control(0x40, &wdoc.vports, version, cp, &app_lookup, &mut objects_buf, &mut handle_offsets);
    emit_simple_control(0x42, &wdoc.app_ids, version, cp, &app_lookup, &mut objects_buf, &mut handle_offsets);
    emit_simple_control(0x44, &wdoc.dim_styles, version, cp, &app_lookup, &mut objects_buf, &mut handle_offsets);

    // Emit Symbol Table Records (+ BLOCK `0x04` and ENDBLK `0x05` entities for each BlockRecord)
    let empty_eed = ExtendedData::default();
    for app in wdoc.app_ids.iter() {
        let (ot, wm, ss, hw) = write_appid_record(app, wdoc.app_ids.handle, version, cp);
        push_record(version, cp, ot, app.handle, &empty_eed, false, &app_lookup, &wm, &ss, &hw, &mut objects_buf, &mut handle_offsets);
    }
    for lt in wdoc.linetypes.iter() {
        let (ot, wm, ss, hw) = write_ltype_record(lt, wdoc.linetypes.handle, version, cp);
        push_record(version, cp, ot, lt.handle, &lt.xdata, false, &app_lookup, &wm, &ss, &hw, &mut objects_buf, &mut handle_offsets);
    }
    for lay in wdoc.layers.iter() {
        let (ot, wm, ss, hw) = write_layer_record(lay, wdoc.layers.handle, version, cp);
        push_record(version, cp, ot, lay.handle, &lay.xdata, false, &app_lookup, &wm, &ss, &hw, &mut objects_buf, &mut handle_offsets);
    }
    for sty in wdoc.text_styles.iter() {
        let (ot, wm, ss, hw) = write_style_record(sty, wdoc.text_styles.handle, version, cp);
        push_record(version, cp, ot, sty.handle, &sty.xdata, false, &app_lookup, &wm, &ss, &hw, &mut objects_buf, &mut handle_offsets);
    }
    for vw in wdoc.views.iter() {
        let (ot, wm, ss, hw) = write_view_record(vw, wdoc.views.handle, version, cp);
        push_record(version, cp, ot, vw.handle, &vw.xdata, false, &app_lookup, &wm, &ss, &hw, &mut objects_buf, &mut handle_offsets);
    }
    for ucs in wdoc.ucs_table.iter() {
        let (ot, wm, ss, hw) = write_ucs_record(ucs, wdoc.ucs_table.handle, version, cp);
        push_record(version, cp, ot, ucs.handle, &ucs.xdata, false, &app_lookup, &wm, &ss, &hw, &mut objects_buf, &mut handle_offsets);
    }
    for vp in wdoc.vports.iter() {
        let (ot, wm, ss, hw) = write_vport_record(vp, wdoc.vports.handle, version, cp);
        push_record(version, cp, ot, vp.handle, &vp.xdata, false, &app_lookup, &wm, &ss, &hw, &mut objects_buf, &mut handle_offsets);
    }
    for ds in wdoc.dim_styles.iter() {
        let (ot, wm, ss, hw) = write_dimstyle_record(ds, wdoc.dim_styles.handle, version, cp);
        push_record(version, cp, ot, ds.handle, &ds.xdata, false, &app_lookup, &wm, &ss, &hw, &mut objects_buf, &mut handle_offsets);
    }

    let default_layer_h = wdoc
        .layers
        .get_by_name("0")
        .map(|l| l.handle)
        .unwrap_or(Handle::NULL);

    for blk in wdoc.blocks.iter() {
        let (ot, wm, ss, hw) = write_block_record(blk, wdoc.blocks.handle, version, cp);
        push_record(version, cp, ot, blk.handle, &blk.xdata, false, &app_lookup, &wm, &ss, &hw, &mut objects_buf, &mut handle_offsets);

        // Emit BLOCK (`0x04`) and ENDBLK (`0x05`) owned by `blk.handle`
        emit_block_begin_and_end(
            blk,
            default_layer_h,
            version,
            cp,
            &app_lookup,
            &mut objects_buf,
            &mut handle_offsets,
        );
    }

    // Emit Non-graphical Objects
    for obj in wdoc.all_objects() {
        let (ot, wm, ss, hw) = write_non_graphical_object(obj, &wdoc, version, cp);
        let ss_opt = if version.uses_string_stream_dwg() {
            Some(&ss)
        } else {
            None
        };
        let rec = build_object_record(
            version,
            cp,
            ot,
            obj.common.handle,
            &obj.common.xdata,
            None,
            false,
            &app_lookup,
            &wm,
            ss_opt,
            &hw,
        );
        handle_offsets.insert(obj.common.handle, objects_buf.len() as u64);
        objects_buf.extend_from_slice(&rec);
    }

    // Emit all Entities and compound sub-records (`VERTEX_*`, `ATTRIB`, `SEQEND`)
    for ent in wdoc.all_entities() {
        let (ot, wm, ss, hw) = write_dwg_entity(ent, &wdoc, version, cp);
        let ss_opt = if version.uses_string_stream_dwg() {
            Some(&ss)
        } else {
            None
        };
        let rec = build_object_record(
            version,
            cp,
            ot,
            ent.common.handle,
            &ent.common.xdata,
            ent.common.proxy_graphics.as_ref(),
            true,
            &app_lookup,
            &wm,
            ss_opt,
            &hw,
        );
        handle_offsets.insert(ent.common.handle, objects_buf.len() as u64);
        objects_buf.extend_from_slice(&rec);

        emit_compound_children(
            ent,
            version,
            cp,
            &app_lookup,
            &mut objects_buf,
            &mut handle_offsets,
        );
    }

    // Build DWG Container Sections
    let mut container = DwgContainer::new(version, cp);
    container.maintenance_version = wdoc.header.maintenance_version;
    container.sections.insert(
        "AcDb:Header".to_string(),
        sections::write_header_section(&wdoc, version),
    );
    container.sections.insert(
        "AcDb:Classes".to_string(),
        sections::write_classes_section(&wdoc, version),
    );
    container
        .sections
        .insert("AcDb:AcDbObjects".to_string(), objects_buf);
    container.sections.insert(
        "AcDb:AuxHeader".to_string(),
        sections::write_aux_header(&wdoc, version),
    );

    let has_summary = !wdoc.summary.title.is_empty()
        || !wdoc.summary.subject.is_empty()
        || !wdoc.summary.author.is_empty()
        || !wdoc.summary.keywords.is_empty()
        || !wdoc.summary.comments.is_empty()
        || !wdoc.summary.last_saved_by.is_empty()
        || !wdoc.summary.revision_number.is_empty()
        || !wdoc.summary.hyperlink_base.is_empty()
        || !wdoc.summary.custom_properties.is_empty();
    if version >= CadVersion::R2004 && has_summary {
        container.sections.insert(
            "AcDb:SummaryInfo".to_string(),
            sections::write_summary_info(&wdoc.summary, version, cp),
        );
    }
    if wdoc.preview.bmp_data.is_some()
        || wdoc.preview.wmf_data.is_some()
        || wdoc.preview.png_data.is_some()
    {
        container.sections.insert(
            "AcDb:Preview".to_string(),
            sections::write_preview_section(&wdoc.preview),
        );
    }
    if !wdoc.acds.records.is_empty() || !wdoc.acds.raw_blob.is_empty() {
        container.sections.insert(
            "AcDb:AcDsPrototype_1b".to_string(),
            sections::write_acds_prototype(&wdoc.acds.records, &wdoc.acds.raw_blob),
        );
    }

    if !version.is_r2004_or_later() {
        let base = u64::from(container_r13_r15::compute_objects_base_offset(&container));
        let rebased: BTreeMap<Handle, u64> = handle_offsets
            .into_iter()
            .map(|(h, off)| (h, off + base))
            .collect();
        container.sections.insert(
            "AcDb:Handles".to_string(),
            sections::write_handles_section(&rebased),
        );
    } else {
        container.sections.insert(
            "AcDb:Handles".to_string(),
            sections::write_handles_section(&handle_offsets),
        );
    }

    pack_dwg(&container, password)
}

#[allow(clippy::too_many_arguments)]
fn push_record(
    version: CadVersion,
    cp: CodePage,
    ot: u16,
    h: Handle,
    xdata: &ExtendedData,
    is_entity: bool,
    app_lookup: &HashMap<String, Handle>,
    wm: &BitWriter,
    ss: &BitWriter,
    hw: &BitWriter,
    objects_buf: &mut Vec<u8>,
    handle_offsets: &mut BTreeMap<Handle, u64>,
) {
    let ss_opt = if version.uses_string_stream_dwg() {
        Some(ss)
    } else {
        None
    };
    let rec = build_object_record(
        version,
        cp,
        ot,
        h,
        xdata,
        None,
        is_entity,
        app_lookup,
        wm,
        ss_opt,
        hw,
    );
    handle_offsets.insert(h, objects_buf.len() as u64);
    objects_buf.extend_from_slice(&rec);
}

#[allow(clippy::too_many_arguments)]
fn emit_simple_control<T: crust_core::tables::TableRecord>(
    ot: u16,
    table: &crust_core::tables::SymbolTable<T>,
    version: CadVersion,
    cp: CodePage,
    app_lookup: &HashMap<String, Handle>,
    objects_buf: &mut Vec<u8>,
    handle_offsets: &mut BTreeMap<Handle, u64>,
) {
    let handles = table.handles();
    let (wm, hw) = write_table_control(
        table.handle,
        table.owner_handle,
        &handles,
        None,
        version,
        cp,
    );
    let rec = build_object_record(
        version,
        cp,
        ot,
        table.handle,
        &table.xdata,
        None,
        false,
        app_lookup,
        &wm,
        None,
        &hw,
    );
    handle_offsets.insert(table.handle, objects_buf.len() as u64);
    objects_buf.extend_from_slice(&rec);
}

fn emit_block_begin_and_end(
    blk: &BlockRecord,
    layer_h: Handle,
    version: CadVersion,
    cp: CodePage,
    app_lookup: &HashMap<String, Handle>,
    objects_buf: &mut Vec<u8>,
    handle_offsets: &mut BTreeMap<Handle, u64>,
) {
    let common_tpl = |h: Handle| EntityCommon {
        handle: h,
        owner_handle: blk.handle,
        layer: "0".to_string(),
        layer_handle: layer_h,
        linetype: "BYLAYER".to_string(),
        ..Default::default()
    };

    // BLOCK (0x04)
    let begin_common = common_tpl(blk.block_begin_handle);
    let mut w = BitWriter::new(version, cp);
    let mut ss = BitWriter::new(version, cp);
    let mut hw = BitWriter::new(version, cp);
    let mut ss_mut = if version.uses_string_stream_dwg() {
        Some(&mut ss)
    } else {
        None
    };
    write_entity_common(&begin_common, &mut w, ss_mut.as_deref_mut(), &mut hw);
    write_str_to(ss_mut.as_deref_mut(), &mut w, &blk.name);
    let _ = ss_mut;
    push_record(
        version,
        cp,
        0x04,
        blk.block_begin_handle,
        &begin_common.xdata,
        true,
        app_lookup,
        &w,
        &ss,
        &hw,
        objects_buf,
        handle_offsets,
    );

    // ENDBLK (0x05)
    let end_common = common_tpl(blk.endblk_handle);
    let mut ew = BitWriter::new(version, cp);
    let ess = BitWriter::new(version, cp);
    let mut ehw = BitWriter::new(version, cp);
    write_entity_common(&end_common, &mut ew, None, &mut ehw);
    push_record(
        version,
        cp,
        0x05,
        blk.endblk_handle,
        &end_common.xdata,
        true,
        app_lookup,
        &ew,
        &ess,
        &ehw,
        objects_buf,
        handle_offsets,
    );
}

fn emit_seqend_record(
    seqend_h: Handle,
    parent_common: &EntityCommon,
    version: CadVersion,
    cp: CodePage,
    app_lookup: &HashMap<String, Handle>,
    objects_buf: &mut Vec<u8>,
    handle_offsets: &mut BTreeMap<Handle, u64>,
) {
    let sc = EntityCommon {
        handle: seqend_h,
        owner_handle: parent_common.handle,
        layer: parent_common.layer.clone(),
        layer_handle: parent_common.layer_handle,
        linetype: "BYLAYER".to_string(),
        ..Default::default()
    };
    let mut w = BitWriter::new(version, cp);
    let ss = BitWriter::new(version, cp);
    let mut hw = BitWriter::new(version, cp);
    write_entity_common(&sc, &mut w, None, &mut hw);
    push_record(
        version,
        cp,
        0x06,
        seqend_h,
        &sc.xdata,
        true,
        app_lookup,
        &w,
        &ss,
        &hw,
        objects_buf,
        handle_offsets,
    );
}

fn emit_compound_children(
    ent: &Entity,
    version: CadVersion,
    cp: CodePage,
    app_lookup: &HashMap<String, Handle>,
    objects_buf: &mut Vec<u8>,
    handle_offsets: &mut BTreeMap<Handle, u64>,
) {
    match &ent.kind {
        EntityKind::Polyline2D(p2) => {
            for v in &p2.vertices {
                let vc = EntityCommon {
                    handle: v.handle,
                    owner_handle: ent.common.handle,
                    layer: ent.common.layer.clone(),
                    layer_handle: ent.common.layer_handle,
                    linetype: "BYLAYER".to_string(),
                    ..Default::default()
                };
                let mut w = BitWriter::new(version, cp);
                let ss = BitWriter::new(version, cp);
                let mut hw = BitWriter::new(version, cp);
                write_entity_common(&vc, &mut w, None, &mut hw);
                w.write_rc(v.flags);
                w.write_3bd(v.position);
                w.write_bd(v.start_width);
                w.write_bd(v.end_width);
                w.write_bd(v.bulge);
                if version >= CadVersion::R2010 {
                    w.write_bl(v.id);
                }
                w.write_bd(v.tangent_dir);
                push_record(version, cp, 0x0A, v.handle, &vc.xdata, true, app_lookup, &w, &ss, &hw, objects_buf, handle_offsets);
            }
            emit_seqend_record(p2.seqend_handle, &ent.common, version, cp, app_lookup, objects_buf, handle_offsets);
        }
        EntityKind::Polyline3D(p3) => {
            for (&vh, &pos) in p3.vertex_handles.iter().zip(p3.vertices.iter()) {
                let vc = EntityCommon {
                    handle: vh,
                    owner_handle: ent.common.handle,
                    layer: ent.common.layer.clone(),
                    layer_handle: ent.common.layer_handle,
                    linetype: "BYLAYER".to_string(),
                    ..Default::default()
                };
                let mut w = BitWriter::new(version, cp);
                let ss = BitWriter::new(version, cp);
                let mut hw = BitWriter::new(version, cp);
                write_entity_common(&vc, &mut w, None, &mut hw);
                w.write_rc(0);
                w.write_3bd(pos);
                push_record(version, cp, 0x0B, vh, &vc.xdata, true, app_lookup, &w, &ss, &hw, objects_buf, handle_offsets);
            }
            emit_seqend_record(p3.seqend_handle, &ent.common, version, cp, app_lookup, objects_buf, handle_offsets);
        }
        EntityKind::PolygonMesh(pm) => {
            for (&vh, &pos) in pm.vertex_handles.iter().zip(pm.vertices.iter()) {
                let vc = EntityCommon {
                    handle: vh,
                    owner_handle: ent.common.handle,
                    layer: ent.common.layer.clone(),
                    layer_handle: ent.common.layer_handle,
                    linetype: "BYLAYER".to_string(),
                    ..Default::default()
                };
                let mut w = BitWriter::new(version, cp);
                let ss = BitWriter::new(version, cp);
                let mut hw = BitWriter::new(version, cp);
                write_entity_common(&vc, &mut w, None, &mut hw);
                w.write_rc(0);
                w.write_3bd(pos);
                push_record(version, cp, 0x0C, vh, &vc.xdata, true, app_lookup, &w, &ss, &hw, objects_buf, handle_offsets);
            }
            emit_seqend_record(pm.seqend_handle, &ent.common, version, cp, app_lookup, objects_buf, handle_offsets);
        }
        EntityKind::PolyfaceMesh(pf) => {
            for (&vh, &pos) in pf.vertex_handles.iter().zip(pf.vertices.iter()) {
                let vc = EntityCommon {
                    handle: vh,
                    owner_handle: ent.common.handle,
                    layer: ent.common.layer.clone(),
                    layer_handle: ent.common.layer_handle,
                    linetype: "BYLAYER".to_string(),
                    ..Default::default()
                };
                let mut w = BitWriter::new(version, cp);
                let ss = BitWriter::new(version, cp);
                let mut hw = BitWriter::new(version, cp);
                write_entity_common(&vc, &mut w, None, &mut hw);
                w.write_rc(0);
                w.write_3bd(pos);
                push_record(version, cp, 0x0D, vh, &vc.xdata, true, app_lookup, &w, &ss, &hw, objects_buf, handle_offsets);
            }
            for face in &pf.faces {
                let fc = EntityCommon {
                    handle: face.handle,
                    owner_handle: ent.common.handle,
                    layer: ent.common.layer.clone(),
                    layer_handle: ent.common.layer_handle,
                    linetype: "BYLAYER".to_string(),
                    ..Default::default()
                };
                let mut w = BitWriter::new(version, cp);
                let ss = BitWriter::new(version, cp);
                let mut hw = BitWriter::new(version, cp);
                write_entity_common(&fc, &mut w, None, &mut hw);
                for &idx in &face.indices {
                    w.write_bs(idx as i16);
                }
                push_record(version, cp, 0x0E, face.handle, &fc.xdata, true, app_lookup, &w, &ss, &hw, objects_buf, handle_offsets);
            }
            emit_seqend_record(pf.seqend_handle, &ent.common, version, cp, app_lookup, objects_buf, handle_offsets);
        }
        EntityKind::Insert(ins) if !ins.attribs.is_empty() => {
            for att in &ins.attribs {
                let mut ac = att.clone();
                ac.common.owner_handle = ent.common.handle;
                if ac.common.layer_handle.is_null() {
                    ac.common.layer_handle = ent.common.layer_handle;
                }
                let att_ent = Entity {
                    common: ac.common.clone(),
                    kind: EntityKind::Attrib(ac),
                };
                let (ot, wm, ss, hw) = write_dwg_entity(&att_ent, &Document::empty_raw(version), version, cp);
                push_record(
                    version,
                    cp,
                    ot,
                    att_ent.common.handle,
                    &att_ent.common.xdata,
                    true,
                    app_lookup,
                    &wm,
                    &ss,
                    &hw,
                    objects_buf,
                    handle_offsets,
                );
            }
            emit_seqend_record(
                ins.seqend_handle,
                &ent.common,
                version,
                cp,
                app_lookup,
                objects_buf,
                handle_offsets,
            );
        }
        _ => {}
    }
}

fn observe_all_doc_handles(doc: &mut Document) {
    let mut seen: Vec<Handle> = vec![
        doc.root_dictionary_handle,
        doc.blocks.handle,
        doc.layers.handle,
        doc.text_styles.handle,
        doc.linetypes.handle,
        doc.views.handle,
        doc.ucs_table.handle,
        doc.vports.handle,
        doc.app_ids.handle,
        doc.dim_styles.handle,
    ];
    for b in doc.blocks.iter() {
        seen.push(b.handle);
        seen.push(b.block_begin_handle);
        seen.push(b.endblk_handle);
    }
    for r in doc.layers.iter() { seen.push(r.handle); }
    for r in doc.text_styles.iter() { seen.push(r.handle); }
    for r in doc.linetypes.iter() { seen.push(r.handle); }
    for r in doc.views.iter() { seen.push(r.handle); }
    for r in doc.ucs_table.iter() { seen.push(r.handle); }
    for r in doc.vports.iter() { seen.push(r.handle); }
    for r in doc.app_ids.iter() { seen.push(r.handle); }
    for r in doc.dim_styles.iter() { seen.push(r.handle); }
    for o in doc.all_objects() { seen.push(o.common.handle); }
    for e in doc.all_entities() {
        seen.push(e.common.handle);
        match &e.kind {
            EntityKind::Polyline2D(p2) => {
                seen.push(p2.seqend_handle);
                for v in &p2.vertices { seen.push(v.handle); }
            }
            EntityKind::Polyline3D(p3) => {
                seen.push(p3.seqend_handle);
                for &vh in &p3.vertex_handles { seen.push(vh); }
            }
            EntityKind::PolygonMesh(pm) => {
                seen.push(pm.seqend_handle);
                for &vh in &pm.vertex_handles { seen.push(vh); }
            }
            EntityKind::PolyfaceMesh(pf) => {
                seen.push(pf.seqend_handle);
                for &vh in &pf.vertex_handles { seen.push(vh); }
                for f in &pf.faces { seen.push(f.handle); }
            }
            EntityKind::Insert(ins) => {
                seen.push(ins.seqend_handle);
                for a in &ins.attribs {
                    seen.push(a.common.handle);
                    seen.push(a.attr.handle);
                }
            }
            _ => {}
        }
    }
    for h in seen {
        doc.handles.observe(h);
    }
}

fn collect_and_register_xdata_apps(doc: &mut Document) {
    let mut apps: Vec<String> = Vec::new();
    let collect_xd = |xd: &ExtendedData, dst: &mut Vec<String>| {
        for app in xd.apps.keys() {
            dst.push(app.clone());
        }
    };
    collect_xd(&doc.blocks.xdata, &mut apps);
    collect_xd(&doc.layers.xdata, &mut apps);
    for l in doc.layers.iter() { collect_xd(&l.xdata, &mut apps); }
    for s in doc.text_styles.iter() { collect_xd(&s.xdata, &mut apps); }
    for lt in doc.linetypes.iter() { collect_xd(&lt.xdata, &mut apps); }
    for v in doc.views.iter() { collect_xd(&v.xdata, &mut apps); }
    for u in doc.ucs_table.iter() { collect_xd(&u.xdata, &mut apps); }
    for vp in doc.vports.iter() { collect_xd(&vp.xdata, &mut apps); }
    for ds in doc.dim_styles.iter() { collect_xd(&ds.xdata, &mut apps); }
    for b in doc.blocks.iter() { collect_xd(&b.xdata, &mut apps); }
    for o in doc.all_objects() { collect_xd(&o.common.xdata, &mut apps); }
    for e in doc.all_entities() {
        collect_xd(&e.common.xdata, &mut apps);
        if let EntityKind::Insert(ins) = &e.kind {
            for a in &ins.attribs {
                collect_xd(&a.common.xdata, &mut apps);
            }
        }
    }
    for app in apps {
        doc.ensure_app_id(&app);
    }
}

fn prepare_doc_handles_for_write(doc: &mut Document) {
    // Ensure BlockRecord begin/end handles exist
    for blk in doc.blocks.iter_mut() {
        if blk.block_begin_handle.is_null() {
            blk.block_begin_handle = doc.handles.alloc();
        }
        if blk.endblk_handle.is_null() {
            blk.endblk_handle = doc.handles.alloc();
        }
    }

    let ms_h = doc
        .blocks
        .get_by_name("*Model_Space")
        .map(|b| b.handle)
        .unwrap_or(Handle::NULL);
    let ps_h = doc
        .blocks
        .get_by_name("*Paper_Space")
        .map(|b| b.handle)
        .unwrap_or(Handle::NULL);
    let default_lay_h = doc
        .layers
        .get_by_name("0")
        .map(|l| l.handle)
        .unwrap_or(Handle::NULL);
    let default_sty_h = doc
        .text_styles
        .get_by_name("STANDARD")
        .map(|s| s.handle)
        .unwrap_or(Handle::NULL);
    let default_dim_h = doc
        .dim_styles
        .get_by_name("STANDARD")
        .map(|d| d.handle)
        .unwrap_or(Handle::NULL);

    // Sync header handles
    if doc.header.clayer_handle.is_null() {
        doc.header.clayer_handle = doc
            .layers
            .get_by_name(&doc.header.clayer_name)
            .map(|l| l.handle)
            .unwrap_or(default_lay_h);
    }
    if doc.header.celtype_handle.is_null() {
        doc.header.celtype_handle = doc
            .linetypes
            .get_by_name(&doc.header.celtype_name)
            .map(|l| l.handle)
            .unwrap_or(Handle::NULL);
    }
    if doc.header.textstyle_handle.is_null() {
        doc.header.textstyle_handle = doc
            .text_styles
            .get_by_name(&doc.header.textstyle_name)
            .map(|s| s.handle)
            .unwrap_or(default_sty_h);
    }
    if doc.header.dimstyle_handle.is_null() {
        doc.header.dimstyle_handle = doc
            .dim_styles
            .get_by_name(&doc.header.dimstyle_name)
            .map(|d| d.handle)
            .unwrap_or(default_dim_h);
    }

    // Build lookups before mutating entities
    let layer_map: HashMap<String, Handle> = doc
        .layers
        .iter()
        .map(|l| (l.name.to_ascii_uppercase(), l.handle))
        .collect();
    let ltype_map: HashMap<String, Handle> = doc
        .linetypes
        .iter()
        .map(|l| (l.name.to_ascii_uppercase(), l.handle))
        .collect();
    let style_map: HashMap<String, Handle> = doc
        .text_styles
        .iter()
        .map(|s| (s.name.to_ascii_uppercase(), s.handle))
        .collect();
    let dim_map: HashMap<String, Handle> = doc
        .dim_styles
        .iter()
        .map(|d| (d.name.to_ascii_uppercase(), d.handle))
        .collect();
    let block_map: HashMap<String, Handle> = doc
        .blocks
        .iter()
        .map(|b| (b.name.to_ascii_uppercase(), b.handle))
        .collect();
    let valid_blocks: HashSet<Handle> = doc.blocks.handles().into_iter().collect();

    // Also link Layer.linetype_handle when missing
    for lay in doc.layers.iter_mut() {
        if lay.linetype_handle.is_null() {
            lay.linetype_handle = ltype_map
                .get(&lay.linetype_name.to_ascii_uppercase())
                .copied()
                .or_else(|| ltype_map.get("CONTINUOUS").copied())
                .unwrap_or(Handle::NULL);
        }
    }

    let ent_handles: Vec<Handle> = doc.all_entities().map(|e| e.common.handle).collect();
    for eh in ent_handles {
        let mut ent = match doc.entity(eh) {
            Some(e) => e.clone(),
            None => continue,
        };

        if ent.common.layer_handle.is_null() {
            ent.common.layer_handle = layer_map
                .get(&ent.common.layer.to_ascii_uppercase())
                .copied()
                .unwrap_or(default_lay_h);
        }
        if ent.common.linetype_handle.is_null() {
            let lt_name = ent.common.linetype.to_ascii_uppercase();
            if lt_name != "BYLAYER" && lt_name != "BYBLOCK" && lt_name != "CONTINUOUS" {
                ent.common.linetype_handle = ltype_map.get(&lt_name).copied().unwrap_or(Handle::NULL);
            } else if let Some(&h) = ltype_map.get(&lt_name) {
                ent.common.linetype_handle = h;
            }
        }
        if ent.common.owner_handle.is_null() || !valid_blocks.contains(&ent.common.owner_handle) {
            ent.common.owner_handle = if ent.common.in_paperspace { ps_h } else { ms_h };
        }
        ent.common.in_paperspace = ent.common.owner_handle == ps_h;

        match &mut ent.kind {
            EntityKind::Text(t) => {
                if t.style_handle.is_null() {
                    t.style_handle = style_map
                        .get(&t.style_name.to_ascii_uppercase())
                        .copied()
                        .unwrap_or(default_sty_h);
                }
            }
            EntityKind::MText(m) => {
                if m.style_handle.is_null() {
                    m.style_handle = style_map
                        .get(&m.style_name.to_ascii_uppercase())
                        .copied()
                        .unwrap_or(default_sty_h);
                }
            }
            EntityKind::Attdef(a) => {
                if a.attr.style_handle.is_null() {
                    a.attr.style_handle = style_map
                        .get(&a.attr.style_name.to_ascii_uppercase())
                        .copied()
                        .unwrap_or(default_sty_h);
                }
            }
            EntityKind::Dimension(d) => {
                if d.common.style_handle.is_null() {
                    d.common.style_handle = dim_map
                        .get(&d.common.style_name.to_ascii_uppercase())
                        .copied()
                        .unwrap_or(default_dim_h);
                }
                if d.common.block_handle.is_null() && !d.common.block_name.is_empty() {
                    d.common.block_handle = block_map
                        .get(&d.common.block_name.to_ascii_uppercase())
                        .copied()
                        .unwrap_or(Handle::NULL);
                }
            }
            EntityKind::Leader(l) => {
                if l.style_handle.is_null() {
                    l.style_handle = dim_map
                        .get(&l.style_name.to_ascii_uppercase())
                        .copied()
                        .unwrap_or(default_dim_h);
                }
            }
            EntityKind::Insert(ins) => {
                if ins.block_handle.is_null() {
                    ins.block_handle = block_map
                        .get(&ins.block_name.to_ascii_uppercase())
                        .copied()
                        .unwrap_or(Handle::NULL);
                }
                if !ins.attribs.is_empty() {
                    if ins.seqend_handle.is_null() {
                        ins.seqend_handle = doc.handles.alloc();
                    }
                    for att in &mut ins.attribs {
                        if att.common.handle.is_null() {
                            att.common.handle = if !att.attr.handle.is_null() {
                                att.attr.handle
                            } else {
                                doc.handles.alloc()
                            };
                        }
                        att.attr.handle = att.common.handle;
                        if att.common.layer_handle.is_null() {
                            att.common.layer_handle = layer_map
                                .get(&att.common.layer.to_ascii_uppercase())
                                .copied()
                                .unwrap_or(ent.common.layer_handle);
                        }
                        if att.attr.style_handle.is_null() {
                            att.attr.style_handle = style_map
                                .get(&att.attr.style_name.to_ascii_uppercase())
                                .copied()
                                .unwrap_or(default_sty_h);
                        }
                    }
                }
            }
            EntityKind::Polyline2D(p2) => {
                for v in &mut p2.vertices {
                    if v.handle.is_null() {
                        v.handle = doc.handles.alloc();
                    }
                }
                if p2.seqend_handle.is_null() {
                    p2.seqend_handle = doc.handles.alloc();
                }
            }
            EntityKind::Polyline3D(p3) => {
                while p3.vertex_handles.len() < p3.vertices.len() {
                    p3.vertex_handles.push(doc.handles.alloc());
                }
                for vh in &mut p3.vertex_handles {
                    if vh.is_null() {
                        *vh = doc.handles.alloc();
                    }
                }
                if p3.seqend_handle.is_null() {
                    p3.seqend_handle = doc.handles.alloc();
                }
            }
            EntityKind::PolygonMesh(pm) => {
                while pm.vertex_handles.len() < pm.vertices.len() {
                    pm.vertex_handles.push(doc.handles.alloc());
                }
                for vh in &mut pm.vertex_handles {
                    if vh.is_null() {
                        *vh = doc.handles.alloc();
                    }
                }
                if pm.seqend_handle.is_null() {
                    pm.seqend_handle = doc.handles.alloc();
                }
            }
            EntityKind::PolyfaceMesh(pf) => {
                while pf.vertex_handles.len() < pf.vertices.len() {
                    pf.vertex_handles.push(doc.handles.alloc());
                }
                for vh in &mut pf.vertex_handles {
                    if vh.is_null() {
                        *vh = doc.handles.alloc();
                    }
                }
                for f in &mut pf.faces {
                    if f.handle.is_null() {
                        f.handle = doc.handles.alloc();
                    }
                }
                if pf.seqend_handle.is_null() {
                    pf.seqend_handle = doc.handles.alloc();
                }
            }
            _ => {}
        }

        let owner_blk = ent.common.owner_handle;
        if let Some(slot) = doc.entity_mut(eh) {
            *slot = ent;
        }
        if let Some(blk) = doc.blocks.get_mut(owner_blk) {
            if !blk.entity_handles.contains(&eh) {
                blk.entity_handles.push(eh);
            }
        }
    }

    doc.sync_handseed();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crust_core::entities::*;
    use crust_core::math::{Point2, Point3, Vec3};
    use crust_core::objects::{AcDsRecord, CadObject, CadObjectKind, DictionaryObject, GroupPair, XRecordObject};
    use crust_core::style::{Color, LineWeight};
    use crust_core::tables::Layer;
    use crust_core::xdata::XDataItem;

    fn build_full_dwg_test_doc(ver: CadVersion) -> Document {
        let mut doc = Document::new(ver);
        doc.summary.title = "Bridge Pier Detail".to_string();
        doc.summary.author = "Crust Engineer".to_string();
        doc.summary.comments = "Multi-version DWG verification".to_string();
        doc.preview.bmp_data = Some(vec![b'B', b'M', 0x42, 0x00, 0x00, 0x00]);
        doc.acds.records.push(AcDsRecord {
            entity_handle: Handle(0x2A),
            schema_name: "AcDb3DSolid".to_string(),
            asm_data: vec![1, 2, 3, 4],
            raw_properties: Vec::new(),
        });

        doc.ensure_layer("STEEL", Color::BLUE);
        doc.add_layer(Layer {
            name: "RGB_NOTES".to_string(),
            color: Color::rgb(12, 200, 140),
            lineweight: LineWeight::Millimeters(35),
            is_on: false,
            ..Default::default()
        });
        doc.ensure_app_id("CRUST_XDATA");

        {
            let mut blk = doc.create_block("VALVE", Point3::ZERO);
            blk.add_circle((0.0, 0.0, 0.0), 4.0);
            blk.add_line((-5.0, 0.0, 0.0), (5.0, 0.0, 0.0));
        }

        // Attach XRecord under NOD
        let nod_h = doc.root_dictionary_handle;
        let xr_h = doc.insert_object(CadObject::new(
            Handle::NULL,
            nod_h,
            CadObjectKind::XRecord(XRecordObject {
                duplicate_cloning: 1,
                entries: vec![
                    GroupPair::string(1, "VALVE_SPEC"),
                    GroupPair::real(40, std::f64::consts::PI),
                    GroupPair::i16(70, 42),
                ],
            }),
        ));
        if let Some(nod) = doc.object_mut(nod_h) {
            if let CadObjectKind::Dictionary(d) = &mut nod.kind {
                d.entries.insert("CRUST_SETTINGS".to_string(), xr_h);
            }
        } else {
            doc.insert_object(CadObject::new(
                nod_h,
                Handle::NULL,
                CadObjectKind::Dictionary(DictionaryObject::default()),
            ));
        }

        let line_h = {
            let mut ms = doc.model_space_mut();
            ms.add_point((1.0, 2.0, 3.0));
            let lh = ms
                .add_line((0.0, 0.0, 0.0), (100.0, 50.0, 10.0))
                .layer("STEEL")
                .color(Color::RED)
                .handle();
            ms.add_circle((25.0, 25.0, 0.0), 12.5);
            ms.add_arc((50.0, 10.0, 0.0), 8.0, 0.0, std::f64::consts::FRAC_PI_2);
            ms.add_ellipse(
                (60.0, 60.0, 0.0),
                Vec3::new(10.0, 0.0, 0.0),
                0.5,
                0.0,
                std::f64::consts::PI,
            );
            ms.add_lwpolyline(
                [
                    LwVertex::with_bulge(0.0, 0.0, 0.5),
                    LwVertex::new(20.0, 0.0),
                    LwVertex::new(20.0, 20.0),
                ],
                true,
            );
            ms.add_entity(Entity::new(EntityKind::Polyline2D(Polyline2DEntity {
                flags: 1,
                vertices: vec![
                    PolylineVertex2D {
                        position: Point3::new(1.0, 1.0, 0.0),
                        bulge: 0.25,
                        ..Default::default()
                    },
                    PolylineVertex2D {
                        position: Point3::new(5.0, 1.0, 0.0),
                        ..Default::default()
                    },
                    PolylineVertex2D {
                        position: Point3::new(5.0, 5.0, 0.0),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            })));
            ms.add_entity(Entity::new(EntityKind::Polyline3D(Polyline3DEntity {
                flags: 8,
                vertices: vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(10.0, 0.0, 5.0),
                    Point3::new(10.0, 10.0, 10.0),
                ],
                ..Default::default()
            })));
            ms.add_text((5.0, 5.0, 0.0), "Section A-A Café", 3.5);
            ms.add_mtext((15.0, 15.0, 0.0), "Steel grade S355J2", 3.0, 40.0);
            ms.add_spline(SplineEntity {
                degree: 2,
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                control_points: vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(5.0, 10.0, 0.0),
                    Point3::new(10.0, 0.0, 0.0),
                ],
                ..Default::default()
            });
            ms.add_hatch(HatchEntity {
                is_solid: true,
                loops: vec![HatchBoundaryLoop {
                    flags: 3,
                    polyline_closed: true,
                    polyline_vertices: vec![
                        HatchPolyVertex { x: 0.0, y: 0.0, bulge: 0.0 },
                        HatchPolyVertex { x: 10.0, y: 0.0, bulge: 0.0 },
                        HatchPolyVertex { x: 10.0, y: 10.0, bulge: 0.0 },
                    ],
                    ..Default::default()
                }],
                ..Default::default()
            });
            ms.add_dimension(DimensionEntity {
                common: DimensionCommon {
                    definition_point: Point3::new(0.0, 10.0, 0.0),
                    text_midpoint: Point3::new(5.0, 11.0, 0.0),
                    user_text: "<>".to_string(),
                    ..Default::default()
                },
                kind: DimensionKind::Aligned {
                    ext_line1_start: Point3::new(0.0, 0.0, 0.0),
                    ext_line2_start: Point3::new(10.0, 0.0, 0.0),
                    oblique_angle: 0.0,
                },
            });
            ms.add_insert("VALVE", (40.0, 40.0, 0.0));
            lh
        };
        if let Some(e) = doc.entity_mut(line_h) {
            e.common.xdata.apps.insert(
                "CRUST_XDATA".to_string(),
                vec![
                    XDataItem::String("Tag-A".to_string()),
                    XDataItem::Int32(2026),
                ],
            );
        }

        // Paper space entity
        {
            let mut ps = doc.paper_space_mut();
            ps.add_line((0.0, 0.0, 0.0), (297.0, 210.0, 0.0));
        }

        let _ = Point2::ZERO;
        doc
    }

    #[test]
    fn pack_and_unpack_all_dwg_containers() {
        for &ver in CadVersion::ALL_DWG {
            let mut c = DwgContainer::new(ver, CodePage::Ansi1252);
            c.sections.insert("AcDb:Header".to_string(), vec![0x11; 512]);
            c.sections.insert("AcDb:Classes".to_string(), vec![0x22; 256]);
            c.sections.insert("AcDb:Handles".to_string(), vec![0x33; 128]);
            c.sections.insert(
                "AcDb:AcDbObjects".to_string(),
                (0..2048).map(|i| (i & 0xFF) as u8).collect(),
            );

            let bytes = pack_dwg(&c, None).unwrap();
            assert_eq!(detect_dwg_version(&bytes).unwrap(), ver);

            let unpacked = unpack_dwg(&bytes, &ReadOptions::strict()).unwrap();
            assert_eq!(unpacked.version, ver);
            assert_eq!(unpacked.section("AcDb:Header").unwrap(), &vec![0x11; 512][..]);
            assert_eq!(unpacked.section("AcDb:Classes").unwrap(), &vec![0x22; 256][..]);
            assert_eq!(unpacked.section("AcDb:Handles").unwrap(), &vec![0x33; 128][..]);
        }
    }

    #[test]
    fn roundtrip_full_dwg_all_8_versions() {
        for &ver in CadVersion::ALL_DWG {
            let doc = build_full_dwg_test_doc(ver);
            let dwg_bytes = write_dwg_version(&doc, ver).unwrap();
            let parsed = read_dwg(&dwg_bytes, &ReadOptions::strict())
                .unwrap_or_else(|e| panic!("failed reading back DWG {:?}: {e}", ver));
            let rt = &parsed.document;

            assert_eq!(rt.version(), ver);
            assert!(rt.layers.contains_name("STEEL"), "missing STEEL in {:?}", ver);
            assert!(rt.layers.contains_name("RGB_NOTES"), "missing RGB_NOTES in {:?}", ver);
            assert!(rt.blocks.contains_name("VALVE"), "missing VALVE block in {:?}", ver);

            // Check ModelSpace entities + PaperSpace entity + VALVE entities
            assert_eq!(rt.model_space().len(), 14, "model space entity count in {:?}", ver);
            assert_eq!(rt.paper_space().len(), 1, "paper space entity count in {:?}", ver);
            assert_eq!(rt.block("VALVE").unwrap().len(), 2, "VALVE entity count in {:?}", ver);

            let steel_lines: Vec<_> = rt.entities_on_layer("STEEL").collect();
            assert_eq!(steel_lines.len(), 1);
            if let EntityKind::Line(l) = &steel_lines[0].kind {
                assert!((l.end.x - 100.0).abs() < 1e-9);
                assert!((l.end.z - 10.0).abs() < 1e-9);
            } else {
                panic!("expected Line on STEEL");
            }
            let xd = steel_lines[0].common.xdata.apps.get("CRUST_XDATA").expect("XDATA missing");
            assert_eq!(xd.len(), 2);

            let has_p2 = rt.model_space().entities().any(|e| match &e.kind {
                EntityKind::Polyline2D(p2) => p2.vertices.len() == 3 && (p2.vertices[0].bulge - 0.25).abs() < 1e-9,
                _ => false,
            });
            assert!(has_p2, "Polyline2D vertices not restored in {:?}", ver);

            let has_p3 = rt.model_space().entities().any(|e| match &e.kind {
                EntityKind::Polyline3D(p3) => p3.vertices.len() == 3 && (p3.vertices[2].z - 10.0).abs() < 1e-9,
                _ => false,
            });
            assert!(has_p3, "Polyline3D vertices not restored in {:?}", ver);

            let has_xrec = rt.all_objects().any(|o| match &o.kind {
                CadObjectKind::XRecord(xr) => xr.entries.len() == 3,
                _ => false,
            });
            assert!(has_xrec, "XRecord not restored in {:?}", ver);

            if ver >= CadVersion::R2004 {
                assert_eq!(rt.summary.title, "Bridge Pier Detail");
                assert_eq!(rt.acds.records.len(), 1);
            }
            assert!(rt.preview.bmp_data.is_some());
        }
    }

    #[test]
    fn r2004_and_r2007_and_r2018_encrypted_full_document_and_rs_recovery() {
        let doc = build_full_dwg_test_doc(CadVersion::R2007);
        for ver in [CadVersion::R2004, CadVersion::R2007, CadVersion::R2018] {
            let mut bytes = write_dwg_encrypted(&doc, ver, "cad-pass-2026").unwrap();

            // Corrupt 2 bytes in R2007 RS header block and test recovery on full document read!
            if ver == CadVersion::R2007 {
                bytes[0x90] ^= 0xFF;
                bytes[0x91] ^= 0xAA;
            }

            assert!(matches!(
                read_dwg(&bytes, &ReadOptions::strict()),
                Err(CadError::InvalidPassword)
            ));
            assert!(matches!(
                read_dwg(&bytes, &ReadOptions::strict().with_password("wrong")),
                Err(CadError::InvalidPassword)
            ));

            let ok = read_dwg(&bytes, &ReadOptions::strict().with_password("cad-pass-2026")).unwrap();
            assert_eq!(ok.document.version(), ver);
            assert_eq!(ok.document.model_space().len(), 14);
            if ver == CadVersion::R2007 {
                assert!(!ok.diagnostics.is_empty());
            }
        }
    }
}
