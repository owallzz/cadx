//! `R13` (`AC1012`), `R14` (`AC1014`), and `R2000` (`AC1015`) DWG physical file container.

use crate::container::DwgContainer;
use crate::crc::crc16_dwg;
use crust_core::codepage::CodePage;
use crust_core::error::{CadError, Diagnostic, ReadMode, ReadOptions, Result};
use crust_core::version::CadVersion;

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
const PREVIEW_SENTINEL_START: [u8; 16] = [
    0x1F, 0x25, 0x6D, 0x07, 0xD4, 0x36, 0x28, 0x28, 0x9D, 0x57, 0xCA, 0x3F, 0x9D, 0x44, 0x10, 0x2B,
];
const PREVIEW_SENTINEL_END: [u8; 16] = [
    0xE0, 0xDA, 0x92, 0xF8, 0x2B, 0xC9, 0xD7, 0xD7, 0x62, 0xA8, 0x35, 0xC0, 0x62, 0xBB, 0xEF, 0xD4,
];
const FILE_HEADER_END_SENTINEL: [u8; 16] = [
    0x95, 0xA0, 0x4E, 0x28, 0x99, 0x82, 0x1A, 0xE5, 0x5E, 0x41, 0xE0, 0x5F, 0x9D, 0x3A, 0x4D, 0x00,
];

fn section_crc_magic(record_count: u32) -> u16 {
    match record_count {
        3 => 0xA598,
        4 => 0x8101,
        5 => 0x3CC4,
        6 => 0x8461,
        _ => 0x8461,
    }
}

fn section_name_for_id(id: u8) -> &'static str {
    match id {
        0 => "AcDb:Header",
        1 => "AcDb:Classes",
        2 => "AcDb:Handles",
        3 => "AcDb:ObjFreeSpace",
        4 => "AcDb:Template",
        5 => "AcDb:AuxHeader",
        _ => "AcDb:Unknown",
    }
}

/// Unpacks an R13–R15 (R13, R14, R2000) DWG file into named logical sections.
pub fn unpack(data: &[u8], version: CadVersion, opts: &ReadOptions) -> Result<DwgContainer> {
    if data.len() < 0x20 {
        return Err(CadError::InvalidFormat("R13-R15 DWG header too short".to_string()));
    }
    let preview_addr = u32::from_le_bytes(data[0x0D..0x11].try_into().unwrap()) as usize;
    let maint = data[0x12];
    let cp_raw = u16::from_le_bytes([data[0x13], data[0x14]]);
    let codepage = CodePage::from_dwg_id(cp_raw);
    let rec_count = u32::from_le_bytes(data[0x15..0x19].try_into().unwrap());
    if rec_count > 16 || 0x19 + (rec_count as usize) * 9 + 2 > data.len() {
        return Err(CadError::InvalidFormat(format!(
            "invalid R13-R15 section locator count {rec_count}"
        )));
    }

    let mut container = DwgContainer::new(version, codepage);
    container.maintenance_version = maint;

    let mut pos = 0x19usize;
    let mut locators = Vec::with_capacity(rec_count as usize);
    for _ in 0..rec_count {
        let rec_id = data[pos];
        let seeker = u32::from_le_bytes(data[pos + 1..pos + 5].try_into().unwrap()) as usize;
        let size = u32::from_le_bytes(data[pos + 5..pos + 9].try_into().unwrap()) as usize;
        locators.push((rec_id, seeker, size));
        pos += 9;
    }

    let expected_crc = u16::from_le_bytes([data[pos], data[pos + 1]]);
    let actual_crc = crc16_dwg(0xC0C1, &data[..pos]) ^ section_crc_magic(rec_count);
    if expected_crc != actual_crc {
        let diag = Diagnostic::warning(
            "DWG_R15_HEADER_CRC",
            format!("R15 file header CRC mismatch: expected {expected_crc:#x}, got {actual_crc:#x}"),
        );
        if opts.mode == ReadMode::Strict {
            return Err(CadError::CrcMismatch {
                context: "R15 file header".to_string(),
                expected: u64::from(expected_crc),
                actual: u64::from(actual_crc),
            });
        }
        container.diagnostics.push(diag);
    }

    let mut max_section_end = pos + 2 + FILE_HEADER_END_SENTINEL.len();
    for (rec_id, seeker, size) in locators {
        if size == 0 || seeker == 0 {
            continue;
        }
        if seeker + size > data.len() {
            return Err(CadError::CorruptData(format!(
                "R15 section {rec_id} ({seeker}..{}) past EOF {}",
                seeker + size,
                data.len()
            )));
        }
        max_section_end = max_section_end.max(seeker + size);
        let raw_slice = &data[seeker..seeker + size];

        let payload = match rec_id {
            0 => unwrap_sentineled_section(
                raw_slice,
                &HEADER_SENTINEL_START,
                &HEADER_SENTINEL_END,
                "AcDb:Header",
                opts.mode,
                &mut container.diagnostics,
            )?,
            1 => unwrap_sentineled_section(
                raw_slice,
                &CLASSES_SENTINEL_START,
                &CLASSES_SENTINEL_END,
                "AcDb:Classes",
                opts.mode,
                &mut container.diagnostics,
            )?,
            _ => raw_slice.to_vec(),
        };
        container
            .sections
            .insert(section_name_for_id(rec_id).to_string(), payload);
    }

    // Preview section if present
    if preview_addr > 0
        && preview_addr + 36 <= data.len()
        && data[preview_addr..preview_addr + 16] == PREVIEW_SENTINEL_START
    {
        let psize = u32::from_le_bytes(
            data[preview_addr + 16..preview_addr + 20]
                .try_into()
                .unwrap(),
        ) as usize;
        let p_end = preview_addr + 20 + psize;
        if p_end <= data.len() {
            container
                .sections
                .insert("AcDb:Preview".to_string(), data[preview_addr + 20..p_end].to_vec());
        }
    }

    // Whole raw object space slice (`AcDb:AcDbObjects` synthetic slice containing the entire file
    // or object region so offset-based object lookup from `AcDb:Handles` works verbatim!)
    container
        .sections
        .insert("AcDb:RawFile".to_string(), data.to_vec());
    let _ = max_section_end;

    Ok(container)
}

fn unwrap_sentineled_section(
    raw: &[u8],
    start_sent: &[u8; 16],
    _end_sent: &[u8; 16],
    name: &str,
    mode: ReadMode,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Vec<u8>> {
    if raw.len() < 38 || &raw[..16] != start_sent {
        return Err(CadError::CorruptData(format!(
            "missing start sentinel for {name}"
        )));
    }
    let data_size = u32::from_le_bytes(raw[16..20].try_into().unwrap()) as usize;
    if 20 + data_size + 2 > raw.len() {
        return Err(CadError::CorruptData(format!(
            "truncated payload in {name}"
        )));
    }
    let crc_offset = 20 + data_size;
    let stored_crc = u16::from_le_bytes([raw[crc_offset], raw[crc_offset + 1]]);
    let calc_crc = crc16_dwg(0xC0C1, &raw[16..crc_offset]);
    if stored_crc != calc_crc {
        if mode == ReadMode::Strict {
            return Err(CadError::CrcMismatch {
                context: name.to_string(),
                expected: u64::from(stored_crc),
                actual: u64::from(calc_crc),
            });
        }
        diagnostics.push(Diagnostic::warning(
            "DWG_SECTION_CRC",
            format!("{name} CRC mismatch: {stored_crc:#x} != {calc_crc:#x}"),
        ));
    }
    Ok(raw[20..20 + data_size].to_vec())
}

fn wrap_sentineled_section(
    start_sent: &[u8; 16],
    end_sent: &[u8; 16],
    payload: &[u8],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(16 + 4 + payload.len() + 2 + 16);
    out.extend_from_slice(start_sent);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    let crc = crc16_dwg(0xC0C1, &out[16..]);
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(end_sent);
    out
}

/// Packs an R13–R15 (`R13`, `R14`, `R2000`) DWG binary buffer.
///
/// Expects caller to supply `AcDb:Header`, `AcDb:Classes`, `AcDb:Handles`, `AcDb:AcDbObjects`
/// (with handle offsets computed relative to `object_base_offset`, or uses `patch_offsets` via a two-pass builder).
pub fn pack(container: &DwgContainer) -> Result<Vec<u8>> {
    // 6 locators: Header(0), Classes(1), Handles(2), ObjFreeSpace(3), Template(4), AuxHeader(5)
    let rec_count = 6u32;
    let locator_table_offset = 0x19usize;
    let header_total_len = locator_table_offset + (rec_count as usize) * 9 + 2 + 16;

    let mut buf = vec![0u8; header_total_len];
    buf[0..6].copy_from_slice(container.version.as_code().as_bytes());
    buf[0x11] = container.version.aux_header_version() as u8;
    buf[0x12] = container.maintenance_version;
    buf[0x13..0x15].copy_from_slice(&(container.codepage as u16).to_le_bytes());
    buf[0x15..0x19].copy_from_slice(&rec_count.to_le_bytes());

    let preview_bytes = container.section("AcDb:Preview").unwrap_or(&[]);
    let preview_addr = if !preview_bytes.is_empty() {
        let addr = buf.len() as u32;
        buf.extend_from_slice(&PREVIEW_SENTINEL_START);
        buf.extend_from_slice(&(preview_bytes.len() as u32).to_le_bytes());
        buf.extend_from_slice(preview_bytes);
        buf.extend_from_slice(&PREVIEW_SENTINEL_END);
        addr
    } else {
        0u32
    };
    buf[0x0D..0x11].copy_from_slice(&preview_addr.to_le_bytes());

    let hdr_wrapped = wrap_sentineled_section(
        &HEADER_SENTINEL_START,
        &HEADER_SENTINEL_END,
        container.section("AcDb:Header").unwrap_or(&[]),
    );
    let hdr_seeker = buf.len() as u32;
    let hdr_size = hdr_wrapped.len() as u32;
    buf.extend_from_slice(&hdr_wrapped);

    let cls_wrapped = wrap_sentineled_section(
        &CLASSES_SENTINEL_START,
        &CLASSES_SENTINEL_END,
        container.section("AcDb:Classes").unwrap_or(&[]),
    );
    let cls_seeker = buf.len() as u32;
    let cls_size = cls_wrapped.len() as u32;
    buf.extend_from_slice(&cls_wrapped);

    // Object data block sits at `objects_seeker`; caller builds handle offsets relative to 0 or pre-rebased.
    // Note: if `AcDb:ObjectsBase` is handled in high-level writer, objects follow Classes directly.
    let objs_bytes = container.section("AcDb:AcDbObjects").unwrap_or(&[]);
    let obj_seeker = buf.len() as u32;
    buf.extend_from_slice(objs_bytes);

    let hdl_bytes = container.section("AcDb:Handles").unwrap_or(&[]);
    let hdl_seeker = buf.len() as u32;
    let hdl_size = hdl_bytes.len() as u32;
    buf.extend_from_slice(hdl_bytes);

    let tmpl_bytes = container.section("AcDb:Template").unwrap_or(&[]);
    let tmpl_seeker = if tmpl_bytes.is_empty() { 0 } else { buf.len() as u32 };
    let tmpl_size = tmpl_bytes.len() as u32;
    buf.extend_from_slice(tmpl_bytes);

    let aux_bytes = container.section("AcDb:AuxHeader").unwrap_or(&[]);
    let aux_seeker = if aux_bytes.is_empty() { 0 } else { buf.len() as u32 };
    let aux_size = aux_bytes.len() as u32;
    buf.extend_from_slice(aux_bytes);

    let _ = obj_seeker;
    let locators = [
        (0u8, hdr_seeker, hdr_size),
        (1u8, cls_seeker, cls_size),
        (2u8, hdl_seeker, hdl_size),
        (3u8, 0u32, 0u32),
        (4u8, tmpl_seeker, tmpl_size),
        (5u8, aux_seeker, aux_size),
    ];

    let mut lp = locator_table_offset;
    for (id, seeker, size) in locators {
        buf[lp] = id;
        buf[lp + 1..lp + 5].copy_from_slice(&seeker.to_le_bytes());
        buf[lp + 5..lp + 9].copy_from_slice(&size.to_le_bytes());
        lp += 9;
    }

    let crc = crc16_dwg(0xC0C1, &buf[..lp]) ^ section_crc_magic(rec_count);
    buf[lp..lp + 2].copy_from_slice(&crc.to_le_bytes());
    buf[lp + 2..lp + 18].copy_from_slice(&FILE_HEADER_END_SENTINEL);

    Ok(buf)
}

/// Computes the exact byte offset where `AcDb:AcDbObjects` starts in a freshly packed R13–R15 file,
/// allowing the high-level DWG writer to emit absolute handle offsets before packing.
pub fn compute_objects_base_offset(container: &DwgContainer) -> u32 {
    let header_total_len = 0x19usize + 6 * 9 + 2 + 16;
    let preview_len = container
        .section("AcDb:Preview")
        .filter(|p| !p.is_empty())
        .map_or(0, |p| 16 + 4 + p.len() + 16);
    let hdr_len = 16 + 4 + container.section("AcDb:Header").unwrap_or(&[]).len() + 2 + 16;
    let cls_len = 16 + 4 + container.section("AcDb:Classes").unwrap_or(&[]).len() + 2 + 16;
    (header_total_len + preview_len + hdr_len + cls_len) as u32
}
