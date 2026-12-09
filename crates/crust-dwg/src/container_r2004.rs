//! `R2004` (`AC1018`) and `R2010`–`R2018` (`AC1024`–`AC1032`) DWG file container.

use crate::container::DwgContainer;
use crate::crc::{adler_dwg_checksum, r2004_header_xor_mask};
use crate::lz77_r18;
use crate::security::{decrypt_section_data, encrypt_section_data, parse_security_section, serialize_security_section};
use crust_core::codepage::CodePage;
use crust_core::error::{CadError, Diagnostic, ReadMode, ReadOptions, Result};
use crust_core::version::CadVersion;
use std::collections::BTreeMap;

const SYSTEM_PAGE_MAGIC_MASK: u32 = 0x4164_536B;
const DATA_PAGE_TYPE: u32 = 0x4163_043B;
const SECTION_MAP_TYPE: u32 = 0x4163_003B;
const PAGE_MAP_TYPE: u32 = 0x4163_0E3B;

/// Unpacks an R2004 / R2010 / R2013 / R2018 DWG file into named sections.
pub fn unpack(data: &[u8], version: CadVersion, opts: &ReadOptions) -> Result<DwgContainer> {
    if data.len() < 0x100 {
        return Err(CadError::InvalidFormat("R2004+ DWG file smaller than 256-byte header".to_string()));
    }

    let maint = data[0x0B];
    let cp_raw = u16::from_le_bytes([data[0x13], data[0x14]]);
    let codepage = CodePage::from_dwg_id(cp_raw);
    let mut container = DwgContainer::new(version, codepage);
    container.maintenance_version = maint;

    // Decrypt 108-byte header block at 0x80..0xEC
    let mask = r2004_header_xor_mask();
    let mut hdr = [0u8; 108];
    for i in 0..108 {
        hdr[i] = data[0x80 + i] ^ mask[i];
    }

    if &hdr[0..11] != b"AcFssFcAJMB" {
        return Err(CadError::InvalidFormat(
            "invalid R2004+ AcFssFcAJMB file signature".to_string(),
        ));
    }

    let stored_hdr_crc = u32::from_le_bytes(hdr[0x68..0x6C].try_into().unwrap());
    let mut hdr_for_crc = hdr;
    hdr_for_crc[0x68..0x6C].copy_from_slice(&[0u8; 4]);
    let calc_hdr_crc = adler_dwg_checksum(0, &hdr_for_crc);
    if stored_hdr_crc != calc_hdr_crc {
        if opts.mode == ReadMode::Strict {
            return Err(CadError::CrcMismatch {
                context: "R2004+ file header".to_string(),
                expected: u64::from(stored_hdr_crc),
                actual: u64::from(calc_hdr_crc),
            });
        }
        container.diagnostics.push(Diagnostic::warning(
            "DWG_R18_HDR_CRC",
            format!("R2004+ header checksum mismatch: {stored_hdr_crc:#x} != {calc_hdr_crc:#x}"),
        ));
    }

    let sec_page_map_addr = u64::from_le_bytes(hdr[0x54..0x5C].try_into().unwrap()) as usize + 0x100;
    let sec_map_id = u32::from_le_bytes(hdr[0x5C..0x60].try_into().unwrap());

    // 1. Read Page Map
    let page_map_raw = read_system_page(data, sec_page_map_addr, opts, &mut container.diagnostics)?;
    let mut page_offsets: BTreeMap<u32, usize> = BTreeMap::new();
    let mut cur_file_off = 0x100usize;
    let mut pm_pos = 0usize;
    while pm_pos + 8 <= page_map_raw.len() {
        let pno = i32::from_le_bytes(page_map_raw[pm_pos..pm_pos + 4].try_into().unwrap());
        let psize = u32::from_le_bytes(page_map_raw[pm_pos + 4..pm_pos + 8].try_into().unwrap()) as usize;
        pm_pos += 8;
        if pno > 0 {
            page_offsets.insert(pno as u32, cur_file_off);
        } else if pno < 0 {
            // Negative page number denotes a gap record followed by 16 bytes (Parent, Left, Right, 0x00)
            pm_pos = pm_pos.saturating_add(16);
        } else if psize == 0 {
            break;
        }
        cur_file_off = cur_file_off.saturating_add(psize);
    }

    // 2. Locate and read Section Map
    let sec_map_addr = page_offsets
        .get(&sec_map_id)
        .copied()
        .ok_or_else(|| CadError::CorruptData(format!("missing R2004+ section map page {sec_map_id}")))?;
    let sec_map_raw = read_system_page(data, sec_map_addr, opts, &mut container.diagnostics)?;
    if sec_map_raw.len() < 20 {
        return Err(CadError::CorruptData("truncated R2004+ section map".to_string()));
    }

    let num_descs = u32::from_le_bytes(sec_map_raw[0..4].try_into().unwrap()) as usize;
    let mut sp = 20usize;

    // Defer encryption verification until `AcDb:Security` (if encrypted sections exist)
    struct RawSectionEntry {
        name: String,
        encrypted: bool,
        buf: Vec<u8>,
    }
    let mut parsed_sections: Vec<RawSectionEntry> = Vec::with_capacity(num_descs);

    for _ in 0..num_descs {
        if sp + 96 > sec_map_raw.len() {
            break;
        }
        let section_size = u64::from_le_bytes(sec_map_raw[sp..sp + 8].try_into().unwrap()) as usize;
        let page_count = u32::from_le_bytes(sec_map_raw[sp + 8..sp + 12].try_into().unwrap()) as usize;
        let max_decomp = u32::from_le_bytes(sec_map_raw[sp + 12..sp + 16].try_into().unwrap()) as usize;
        let compressed = u32::from_le_bytes(sec_map_raw[sp + 20..sp + 24].try_into().unwrap());
        let section_id = u32::from_le_bytes(sec_map_raw[sp + 24..sp + 28].try_into().unwrap());
        let encrypted = u32::from_le_bytes(sec_map_raw[sp + 28..sp + 32].try_into().unwrap());
        let name_bytes = &sec_map_raw[sp + 32..sp + 96];
        let name_end = name_bytes.iter().position(|&b| b == 0).unwrap_or(64);
        let name = String::from_utf8_lossy(&name_bytes[..name_end]).into_owned();
        sp += 96;

        if section_size > opts.max_file_size {
            return Err(CadError::LimitExceeded(format!(
                "section '{name}' size {section_size} exceeds limit"
            )));
        }
        let mut out_buf = vec![0u8; section_size];

        for _ in 0..page_count {
            if sp + 16 > sec_map_raw.len() {
                break;
            }
            let page_no = u32::from_le_bytes(sec_map_raw[sp..sp + 4].try_into().unwrap());
            let data_size = u32::from_le_bytes(sec_map_raw[sp + 4..sp + 8].try_into().unwrap()) as usize;
            let start_off = u64::from_le_bytes(sec_map_raw[sp + 8..sp + 16].try_into().unwrap()) as usize;
            sp += 16;

            let Some(&pfile_off) = page_offsets.get(&page_no) else {
                if opts.mode == ReadMode::Strict {
                    return Err(CadError::CorruptData(format!(
                        "missing R2004+ page {page_no} for section '{name}'"
                    )));
                }
                container.diagnostics.push(Diagnostic::warning(
                    "DWG_MISSING_PAGE",
                    format!("missing page {page_no} for section '{name}'"),
                ));
                continue;
            };
            if pfile_off + 32 > data.len() {
                return Err(CadError::CorruptData("R2004+ data page header out of bounds".to_string()));
            }

            let xor_mask = SYSTEM_PAGE_MAGIC_MASK ^ (pfile_off as u32);
            let mut phdr = [0u32; 8];
            for (k, word) in phdr.iter_mut().enumerate() {
                let raw_w = u32::from_le_bytes(data[pfile_off + k * 4..pfile_off + k * 4 + 4].try_into().unwrap());
                *word = raw_w ^ xor_mask;
            }
            if phdr[0] != DATA_PAGE_TYPE {
                return Err(CadError::CorruptData(format!(
                    "unexpected R2004+ data page marker {:#x} in '{name}'",
                    phdr[0]
                )));
            }
            let _ = section_id;
            let on_disk_comp = (phdr[2] as usize).max(data_size);
            let padded_size = (on_disk_comp + 31) & !31;
            let data_start = pfile_off + 32;
            let data_end = (data_start + padded_size).min(data.len());
            if data_start + data_size > data.len() {
                return Err(CadError::CorruptData("R2004+ data page body truncated".to_string()));
            }

            let stored_dcrc = phdr[6];
            let calc_dcrc = adler_dwg_checksum(0, &data[data_start..data_end]);
            if stored_dcrc != calc_dcrc && opts.mode == ReadMode::Strict {
                // Note: some CAD exporters checksum unpadded bytes [..data_size] rather than padded bytes
                let alt_dcrc = adler_dwg_checksum(0, &data[data_start..data_start + data_size]);
                if stored_dcrc != alt_dcrc {
                    return Err(CadError::CrcMismatch {
                        context: format!("data page {page_no} in '{name}'"),
                        expected: u64::from(stored_dcrc),
                        actual: u64::from(calc_dcrc),
                    });
                }
            }

            let expected_decomp = max_decomp.min(section_size.saturating_sub(start_off));
            let comp_end = (data_start + on_disk_comp).min(data.len());
            let decoded = if compressed == 2 {
                lz77_r18::decompress_range(
                    &data[data_start..comp_end],
                    expected_decomp,
                    max_decomp.max(expected_decomp),
                )?
            } else {
                let copy_len = data_size.min(expected_decomp);
                data[data_start..data_start + copy_len].to_vec()
            };
            let copy_n = expected_decomp
                .min(decoded.len())
                .min(out_buf.len().saturating_sub(start_off));
            out_buf[start_off..start_off + copy_n].copy_from_slice(&decoded[..copy_n]);
        }

        if !name.is_empty() {
            parsed_sections.push(RawSectionEntry {
                name,
                encrypted: encrypted == 1,
                buf: out_buf,
            });
        }
    }

    // Decrypt if encrypted (`AcDb:Security` present)
    let sec_hdr = parsed_sections
        .iter()
        .find(|s| s.name == "AcDb:Security")
        .map(|s| parse_security_section(&s.buf))
        .transpose()?;

    for mut sec in parsed_sections {
        if sec.encrypted && sec.name != "AcDb:Security" {
            if let Some(ref sh) = sec_hdr {
                decrypt_section_data(sh, opts.password.as_deref(), &mut sec.buf)?;
            }
        }
        container.sections.insert(sec.name, sec.buf);
    }

    Ok(container)
}

fn read_system_page(
    data: &[u8],
    offset: usize,
    opts: &ReadOptions,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Vec<u8>> {
    if offset + 20 > data.len() {
        return Err(CadError::CorruptData("R2004+ system page header out of bounds".to_string()));
    }
    let page_type = u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap());
    if !matches!(page_type, PAGE_MAP_TYPE | SECTION_MAP_TYPE | DATA_PAGE_TYPE) {
        return Err(CadError::CorruptData(format!(
            "unexpected R2004+ system page magic {page_type:#x}"
        )));
    }
    let decomp_size = u32::from_le_bytes(data[offset + 4..offset + 8].try_into().unwrap()) as usize;
    let comp_size = u32::from_le_bytes(data[offset + 8..offset + 12].try_into().unwrap()) as usize;
    let comp_type = u32::from_le_bytes(data[offset + 12..offset + 16].try_into().unwrap());
    let stored_crc = u32::from_le_bytes(data[offset + 16..offset + 20].try_into().unwrap());

    if decomp_size > opts.max_file_size || offset + 20 + comp_size > data.len() {
        return Err(CadError::CorruptData("R2004+ system page size out of bounds".to_string()));
    }
    let compressed = &data[offset + 20..offset + 20 + comp_size];
    let calc_crc = adler_dwg_checksum(0, compressed);
    if stored_crc != calc_crc {
        if opts.mode == ReadMode::Strict {
            return Err(CadError::CrcMismatch {
                context: "R2004+ system page".to_string(),
                expected: u64::from(stored_crc),
                actual: u64::from(calc_crc),
            });
        }
        diagnostics.push(Diagnostic::warning(
            "DWG_SYS_PAGE_CRC",
            format!("R2004+ system page checksum mismatch: {stored_crc:#x} != {calc_crc:#x}"),
        ));
    }
    if comp_type == 2 {
        lz77_r18::decompress(compressed, decomp_size)
    } else {
        Ok(compressed[..decomp_size.min(compressed.len())].to_vec())
    }
}

/// Packs an R2004 / R2010–R2018 DWG binary buffer cleanly (supporting optional RC4 password encryption).
pub fn pack(container: &DwgContainer, password: Option<&str>) -> Result<Vec<u8>> {
    const MAX_PAGE_DECOMP: usize = 0x7400;

    let mut sections_to_pack: Vec<(String, Vec<u8>, u32)> = Vec::new();
    let mut encrypt_flag = 0u32;

    if let Some(pw) = password {
        // Build combined AcDb:Security header using first non-empty payload salt/key so all encrypted sections share key
        let sample_buf = Vec::new();
        let mut temp = sample_buf;
        let sec_meta = encrypt_section_data(pw, &mut temp);
        let sec_bytes = serialize_security_section(&sec_meta);
        sections_to_pack.push(("AcDb:Security".to_string(), sec_bytes, 0));
        encrypt_flag = 1;
    }

    for (name, bytes) in &container.sections {
        if name == "AcDb:Security" || name == "AcDb:RawFile" {
            continue;
        }
        let mut payload = bytes.clone();
        if let Some(pw) = password {
            let mut rc4 = crate::security::Rc4::new(&crate::security::derive_dwg_rc4_key(
                pw,
                b"CRUST_DWG_SALT01",
            ));
            rc4.apply_keystream(&mut payload);
        }
        sections_to_pack.push((name.clone(), payload, encrypt_flag));
    }

    let mut out = vec![0u8; 0x100];
    out[0..6].copy_from_slice(container.version.as_code().as_bytes());
    out[0x0B] = container.maintenance_version;
    out[0x11] = container.version.aux_header_version() as u8;
    out[0x12] = container.maintenance_version;
    out[0x13..0x15].copy_from_slice(&(container.codepage as u16).to_le_bytes());

    let mut page_map_entries: Vec<(i32, u32)> = Vec::new();
    let mut sec_map_buf = Vec::new();
    sec_map_buf.extend_from_slice(&(sections_to_pack.len() as u32).to_le_bytes());
    sec_map_buf.extend_from_slice(&2u32.to_le_bytes());
    sec_map_buf.extend_from_slice(&(MAX_PAGE_DECOMP as u32).to_le_bytes());
    sec_map_buf.extend_from_slice(&0u32.to_le_bytes());
    sec_map_buf.extend_from_slice(&0u32.to_le_bytes());

    let mut next_page_id = 1i32;

    for (sec_idx, (name, bytes, enc)) in sections_to_pack.iter().enumerate() {
        let total_size = bytes.len();
        let page_chunks: Vec<&[u8]> = if total_size == 0 {
            vec![&[]]
        } else {
            bytes.chunks(MAX_PAGE_DECOMP).collect()
        };

        sec_map_buf.extend_from_slice(&(total_size as u64).to_le_bytes());
        sec_map_buf.extend_from_slice(&(page_chunks.len() as u32).to_le_bytes());
        sec_map_buf.extend_from_slice(&(MAX_PAGE_DECOMP as u32).to_le_bytes());
        sec_map_buf.extend_from_slice(&0u32.to_le_bytes());
        sec_map_buf.extend_from_slice(&2u32.to_le_bytes()); // compressed
        sec_map_buf.extend_from_slice(&((sec_idx as u32) + 1).to_le_bytes());
        sec_map_buf.extend_from_slice(&enc.to_le_bytes());
        let mut name_arr = [0u8; 64];
        let copy_n = name.len().min(63);
        name_arr[..copy_n].copy_from_slice(&name.as_bytes()[..copy_n]);
        sec_map_buf.extend_from_slice(&name_arr);

        let mut start_off = 0u64;
        for chunk in page_chunks {
            let page_no = next_page_id as u32;
            next_page_id += 1;
            let page_file_off = out.len();

            let comp = lz77_r18::compress_safe(chunk);
            let data_size = comp.len();
            let padded_size = (data_size + 31) & !31;
            let mut padded = vec![0u8; padded_size];
            padded[..data_size].copy_from_slice(&comp);

            let dcrc = adler_dwg_checksum(0, &padded);
            let xor_mask = SYSTEM_PAGE_MAGIC_MASK ^ (page_file_off as u32);

            let mut phdr = [0u32; 8];
            phdr[0] = DATA_PAGE_TYPE;
            phdr[1] = (sec_idx as u32) + 1;
            phdr[2] = data_size as u32;
            phdr[3] = MAX_PAGE_DECOMP as u32;
            phdr[4] = start_off as u32;
            phdr[5] = 0;
            phdr[6] = dcrc;
            phdr[7] = 0;

            for word in phdr {
                out.extend_from_slice(&(word ^ xor_mask).to_le_bytes());
            }
            out.extend_from_slice(&padded);

            let disk_page_len = (out.len() - page_file_off) as u32;
            page_map_entries.push((page_no as i32, disk_page_len));

            sec_map_buf.extend_from_slice(&page_no.to_le_bytes());
            sec_map_buf.extend_from_slice(&(data_size as u32).to_le_bytes());
            sec_map_buf.extend_from_slice(&start_off.to_le_bytes());

            start_off += chunk.len() as u64;
        }
    }

    // Emit Section Map system page
    let sec_map_id = next_page_id as u32;
    next_page_id += 1;
    let sec_map_file_off = out.len();
    write_system_page(&mut out, SECTION_MAP_TYPE, &sec_map_buf);
    let sec_map_disk_len = (out.len() - sec_map_file_off) as u32;
    page_map_entries.push((sec_map_id as i32, sec_map_disk_len));

    // Serialize Page Map and append itself last
    let page_map_id = next_page_id as u32;
    let page_map_file_off = out.len();
    let mut pm_raw = Vec::with_capacity((page_map_entries.len() + 2) * 8);
    for &(id, sz) in &page_map_entries {
        pm_raw.extend_from_slice(&id.to_le_bytes());
        pm_raw.extend_from_slice(&sz.to_le_bytes());
    }
    pm_raw.extend_from_slice(&(page_map_id as i32).to_le_bytes());
    pm_raw.extend_from_slice(&0u32.to_le_bytes()); // self placeholder (not needed on read)
    pm_raw.extend_from_slice(&0i32.to_le_bytes());
    pm_raw.extend_from_slice(&0u32.to_le_bytes());

    write_system_page(&mut out, PAGE_MAP_TYPE, &pm_raw);

    // Fill 108-byte encrypted file header at 0x80..0xEC
    let mut hdr = [0u8; 108];
    hdr[0..12].copy_from_slice(b"AcFssFcAJMB\0");
    hdr[0x10..0x14].copy_from_slice(&0x6Cu32.to_le_bytes());
    hdr[0x14..0x18].copy_from_slice(&0x04u32.to_le_bytes());
    hdr[0x24..0x28].copy_from_slice(&1u32.to_le_bytes());
    hdr[0x28..0x2C].copy_from_slice(&page_map_id.to_le_bytes());
    hdr[0x2C..0x34].copy_from_slice(&((out.len() - 0x100) as u64).to_le_bytes());
    hdr[0x40..0x44].copy_from_slice(&(sections_to_pack.len() as u32).to_le_bytes());
    hdr[0x44..0x48].copy_from_slice(&0x20u32.to_le_bytes());
    hdr[0x48..0x4C].copy_from_slice(&0x80u32.to_le_bytes());
    hdr[0x4C..0x50].copy_from_slice(&0x40u32.to_le_bytes());
    hdr[0x50..0x54].copy_from_slice(&page_map_id.to_le_bytes());
    hdr[0x54..0x5C].copy_from_slice(&((page_map_file_off - 0x100) as u64).to_le_bytes());
    hdr[0x5C..0x60].copy_from_slice(&sec_map_id.to_le_bytes());

    let hcrc = adler_dwg_checksum(0, &hdr);
    hdr[0x68..0x6C].copy_from_slice(&hcrc.to_le_bytes());

    let mask = r2004_header_xor_mask();
    for i in 0..108 {
        out[0x80 + i] = hdr[i] ^ mask[i];
    }

    Ok(out)
}

fn write_system_page(out: &mut Vec<u8>, page_type: u32, raw_payload: &[u8]) {
    let comp = lz77_r18::compress_safe(raw_payload);
    let crc = adler_dwg_checksum(0, &comp);
    out.extend_from_slice(&page_type.to_le_bytes());
    out.extend_from_slice(&(raw_payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&comp);
}
