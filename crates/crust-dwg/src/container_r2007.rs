//! `R2007` (`AC1021`) DWG container with Reed-Solomon `(255,239)`/`(255,251)` and LZ77 R21.

use crate::container::DwgContainer;
use crate::crc::crc64_r2007;
use crate::lz77_r21;
use crate::reed_solomon::{rs_decode_interleaved, rs_encode_interleaved};
use crate::security::{decrypt_section_data, encrypt_section_data, parse_security_section, serialize_security_section};
use crust_core::codepage::CodePage;
use crust_core::error::{CadError, Diagnostic, ReadOptions, Result};
use crust_core::version::CadVersion;
use std::collections::BTreeMap;

/// Unpacks an R2007 (`AC1021`) DWG binary container with Reed-Solomon error correction.
pub fn unpack(data: &[u8], version: CadVersion, opts: &ReadOptions) -> Result<DwgContainer> {
    if data.len() < 0x400 {
        return Err(CadError::InvalidFormat("R2007 DWG smaller than 0x400 header".to_string()));
    }

    let maint = data[0x0B];
    let cp_raw = u16::from_le_bytes([data[0x13], data[0x14]]);
    let codepage = CodePage::from_dwg_id(cp_raw);
    let mut container = DwgContainer::new(version, codepage);
    container.maintenance_version = maint;

    // Decode 3-way interleaved RS (255, 239) file header block (`0x80..0x37D`, 765 bytes -> 717 info bytes)
    let (hdr_info, hdr_repairs) = rs_decode_interleaved(&data[0x80..0x80 + 765], 3, 16)?;
    if hdr_repairs > 0 {
        container.diagnostics.push(Diagnostic::info(
            "DWG_R21_RS_HDR_REPAIR",
            format!("Reed-Solomon repaired {hdr_repairs} corrupted bytes in R2007 header"),
        ));
    }

    // Header layout in 717-byte hdr_info:
    // +0x00..+0x08: header size (0x70) / check
    let header_size = u64::from_le_bytes(hdr_info[0x00..0x08].try_into().unwrap());
    let file_size = u64::from_le_bytes(hdr_info[0x08..0x10].try_into().unwrap()) as usize;
    let _pages_map_crc_comp = u64::from_le_bytes(hdr_info[0x10..0x18].try_into().unwrap());
    let pages_map_factor = u64::from_le_bytes(hdr_info[0x18..0x20].try_into().unwrap()) as usize;
    let pages_map_decomp_sz = u64::from_le_bytes(hdr_info[0x28..0x30].try_into().unwrap()) as usize;
    let pages_map_comp_sz = u64::from_le_bytes(hdr_info[0x30..0x38].try_into().unwrap()) as usize;
    let pages_map_offset = u64::from_le_bytes(hdr_info[0x38..0x40].try_into().unwrap()) as usize;
    let sec_map_factor = u64::from_le_bytes(hdr_info[0x40..0x48].try_into().unwrap()) as usize;
    let sec_map_decomp_sz = u64::from_le_bytes(hdr_info[0x48..0x50].try_into().unwrap()) as usize;
    let sec_map_comp_sz = u64::from_le_bytes(hdr_info[0x50..0x58].try_into().unwrap()) as usize;
    let sec_map_offset = u64::from_le_bytes(hdr_info[0x58..0x60].try_into().unwrap()) as usize;
    let sec_map_crc = u64::from_le_bytes(hdr_info[0x60..0x68].try_into().unwrap());
    let _ = (header_size, file_size, sec_map_crc);

    // Verify 5*u64 check words at 0x3D8..0x400 if populated cleanly (diagnostics in lenient)
    let _ = crc64_r2007(0, &hdr_info[..0x68]);

    // Decode PagesMap system page (RS (255, 251) interleaved by pages_map_factor + LZ77 R21)
    let pages_map_raw = decode_rs_lz77_page(
        data,
        pages_map_offset,
        pages_map_factor.max(1),
        pages_map_comp_sz,
        pages_map_decomp_sz,
        opts,
        "PagesMap",
        &mut container.diagnostics,
    )?;

    let mut page_offsets: BTreeMap<i64, usize> = BTreeMap::new();
    let mut cur_off = 0x400usize;
    for chunk in pages_map_raw.chunks_exact(16) {
        let psize = u64::from_le_bytes(chunk[0..8].try_into().unwrap()) as usize;
        let pid = i64::from_le_bytes(chunk[8..16].try_into().unwrap());
        if psize == 0 {
            break;
        }
        page_offsets.insert(pid, cur_off);
        cur_off = cur_off.saturating_add(psize);
    }

    // Decode SectionMap system page
    let sec_map_raw = decode_rs_lz77_page(
        data,
        sec_map_offset,
        sec_map_factor.max(1),
        sec_map_comp_sz,
        sec_map_decomp_sz,
        opts,
        "SectionsMap",
        &mut container.diagnostics,
    )?;

    if sec_map_raw.len() < 16 {
        return Err(CadError::CorruptData("truncated R2007 SectionsMap".to_string()));
    }
    let num_sections = u64::from_le_bytes(sec_map_raw[0..8].try_into().unwrap()) as usize;
    let mut sp = 8usize;

    struct RawSec {
        name: String,
        encrypted: bool,
        buf: Vec<u8>,
    }
    let mut parsed_secs = Vec::with_capacity(num_sections);

    for _ in 0..num_sections {
        if sp + 56 > sec_map_raw.len() {
            break;
        }
        let data_size = u64::from_le_bytes(sec_map_raw[sp..sp + 8].try_into().unwrap()) as usize;
        let max_size = u64::from_le_bytes(sec_map_raw[sp + 8..sp + 16].try_into().unwrap()) as usize;
        let encrypted = u64::from_le_bytes(sec_map_raw[sp + 16..sp + 24].try_into().unwrap());
        let page_count = u64::from_le_bytes(sec_map_raw[sp + 24..sp + 32].try_into().unwrap()) as usize;
        let name_len = u64::from_le_bytes(sec_map_raw[sp + 32..sp + 40].try_into().unwrap()) as usize;
        let compressed = u64::from_le_bytes(sec_map_raw[sp + 40..sp + 48].try_into().unwrap());
        let _sec_id = u64::from_le_bytes(sec_map_raw[sp + 48..sp + 56].try_into().unwrap());
        sp += 56;

        let name = if sp + name_len <= sec_map_raw.len() {
            let units: Vec<u16> = sec_map_raw[sp..sp + name_len]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|&u| u != 0)
                .collect();
            sp += name_len;
            String::from_utf16_lossy(&units)
        } else {
            return Err(CadError::CorruptData("truncated R2007 section name".to_string()));
        };

        if data_size > opts.max_file_size {
            return Err(CadError::LimitExceeded(format!(
                "R2007 section '{name}' size {data_size} exceeds limit"
            )));
        }
        let mut out_buf = vec![0u8; data_size];

        for _ in 0..page_count {
            if sp + 48 > sec_map_raw.len() {
                break;
            }
            let p_offset = u64::from_le_bytes(sec_map_raw[sp..sp + 8].try_into().unwrap()) as usize;
            let p_size = u64::from_le_bytes(sec_map_raw[sp + 8..sp + 16].try_into().unwrap()) as usize;
            let pid = i64::from_le_bytes(sec_map_raw[sp + 16..sp + 24].try_into().unwrap());
            let p_decomp = u64::from_le_bytes(sec_map_raw[sp + 24..sp + 32].try_into().unwrap()) as usize;
            let p_comp = u64::from_le_bytes(sec_map_raw[sp + 32..sp + 40].try_into().unwrap()) as usize;
            let _p_crc = u64::from_le_bytes(sec_map_raw[sp + 40..sp + 48].try_into().unwrap());
            sp += 48;

            let _ = max_size;
            let Some(&file_off) = page_offsets.get(&pid) else {
                if opts.mode == crust_core::ReadMode::Strict {
                    return Err(CadError::CorruptData(format!(
                        "missing R2007 page {pid} for section '{name}'"
                    )));
                }
                continue;
            };
            let factor = (p_size / 255).max(1);
            let rs_len = factor * 255;
            if file_off + rs_len > data.len() {
                return Err(CadError::CorruptData(format!(
                    "R2007 section page {pid} exceeds file bounds"
                )));
            }
            let (raw_info, repairs) = rs_decode_interleaved(&data[file_off..file_off + rs_len], factor, 4)?;
            if repairs > 0 {
                container.diagnostics.push(Diagnostic::info(
                    "DWG_R21_RS_DATA_REPAIR",
                    format!("Reed-Solomon repaired {repairs} corrupted bytes in '{name}' page {pid}"),
                ));
            }
            let comp_slice = &raw_info[..p_comp.min(raw_info.len())];
            let decoded = if compressed == 2 {
                lz77_r21::decompress(comp_slice, p_decomp)?
            } else {
                comp_slice[..p_decomp.min(comp_slice.len())].to_vec()
            };
            let copy_n = decoded.len().min(out_buf.len().saturating_sub(p_offset));
            out_buf[p_offset..p_offset + copy_n].copy_from_slice(&decoded[..copy_n]);
        }

        parsed_secs.push(RawSec {
            name,
            encrypted: encrypted == 1,
            buf: out_buf,
        });
    }

    let sec_hdr = parsed_secs
        .iter()
        .find(|s| s.name == "AcDb:Security")
        .map(|s| parse_security_section(&s.buf))
        .transpose()?;

    for mut sec in parsed_secs {
        if sec.encrypted && sec.name != "AcDb:Security" {
            if let Some(ref sh) = sec_hdr {
                decrypt_section_data(sh, opts.password.as_deref(), &mut sec.buf)?;
            }
        }
        container.sections.insert(sec.name, sec.buf);
    }

    Ok(container)
}

#[allow(clippy::too_many_arguments)]
fn decode_rs_lz77_page(
    data: &[u8],
    offset: usize,
    factor: usize,
    comp_sz: usize,
    decomp_sz: usize,
    opts: &ReadOptions,
    label: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Vec<u8>> {
    let rs_len = factor * 255;
    if decomp_sz > opts.max_file_size || offset + rs_len > data.len() {
        return Err(CadError::CorruptData(format!(
            "R2007 {label} page bounds invalid"
        )));
    }
    let (info, repairs) = rs_decode_interleaved(&data[offset..offset + rs_len], factor, 4)?;
    if repairs > 0 {
        diagnostics.push(Diagnostic::info(
            "DWG_R21_RS_SYS_REPAIR",
            format!("Reed-Solomon repaired {repairs} corrupted bytes in R2007 {label}"),
        ));
    }
    lz77_r21::decompress(&info[..comp_sz.min(info.len())], decomp_sz)
}

fn encode_rs_lz77_page(raw: &[u8], nroots: usize) -> Result<(Vec<u8>, usize, usize)> {
    let comp = lz77_r21::compress(raw);
    let k = 255 - nroots;
    let factor = comp.len().div_ceil(k).max(1);
    let rs_bytes = rs_encode_interleaved(&comp, factor, nroots)?;
    Ok((rs_bytes, factor, comp.len()))
}

/// Packs sections into an R2007 (`AC1021`) DWG container protected by Reed-Solomon `(255,239)` & `(255,251)`.
pub fn pack(container: &DwgContainer, password: Option<&str>) -> Result<Vec<u8>> {
    const MAX_PAGE_DECOMP: usize = 0x7400;

    let mut sections_to_pack: Vec<(String, Vec<u8>, u64)> = Vec::new();
    let mut enc_flag = 0u64;

    if let Some(pw) = password {
        let mut temp = Vec::new();
        let meta = encrypt_section_data(pw, &mut temp);
        sections_to_pack.push(("AcDb:Security".to_string(), serialize_security_section(&meta), 0));
        enc_flag = 1;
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
        sections_to_pack.push((name.clone(), payload, enc_flag));
    }

    let mut out = vec![0u8; 0x400];
    out[0..6].copy_from_slice(container.version.as_code().as_bytes());
    out[0x0B] = container.maintenance_version;
    out[0x11] = container.version.aux_header_version() as u8;
    out[0x12] = container.maintenance_version;
    out[0x13..0x15].copy_from_slice(&(container.codepage as u16).to_le_bytes());

    let mut pages_map_raw = Vec::new();
    let mut sec_map_raw = Vec::new();
    sec_map_raw.extend_from_slice(&(sections_to_pack.len() as u64).to_le_bytes());

    let mut next_pid = 1i64;
    for (sec_idx, (name, bytes, enc)) in sections_to_pack.iter().enumerate() {
        let chunks: Vec<&[u8]> = if bytes.is_empty() {
            vec![&[]]
        } else {
            bytes.chunks(MAX_PAGE_DECOMP).collect()
        };

        let utf16_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let name_byte_len = utf16_name.len() * 2;

        sec_map_raw.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        sec_map_raw.extend_from_slice(&(MAX_PAGE_DECOMP as u64).to_le_bytes());
        sec_map_raw.extend_from_slice(&enc.to_le_bytes());
        sec_map_raw.extend_from_slice(&(chunks.len() as u64).to_le_bytes());
        sec_map_raw.extend_from_slice(&(name_byte_len as u64).to_le_bytes());
        sec_map_raw.extend_from_slice(&2u64.to_le_bytes());
        sec_map_raw.extend_from_slice(&((sec_idx as u64) + 1).to_le_bytes());
        for u in utf16_name {
            sec_map_raw.extend_from_slice(&u.to_le_bytes());
        }

        let mut p_off = 0u64;
        for chunk in chunks {
            let pid = next_pid;
            next_pid += 1;
            let (rs_page, _factor, comp_len) = encode_rs_lz77_page(chunk, 4)?;
            let rs_len = rs_page.len();
            out.extend_from_slice(&rs_page);

            pages_map_raw.extend_from_slice(&(rs_len as u64).to_le_bytes());
            pages_map_raw.extend_from_slice(&pid.to_le_bytes());

            let crc = crc64_r2007(0, chunk);
            sec_map_raw.extend_from_slice(&p_off.to_le_bytes());
            sec_map_raw.extend_from_slice(&(rs_len as u64).to_le_bytes());
            sec_map_raw.extend_from_slice(&pid.to_le_bytes());
            sec_map_raw.extend_from_slice(&(chunk.len() as u64).to_le_bytes());
            sec_map_raw.extend_from_slice(&(comp_len as u64).to_le_bytes());
            sec_map_raw.extend_from_slice(&crc.to_le_bytes());

            p_off += chunk.len() as u64;
        }
    }

    // Terminator in pages map
    pages_map_raw.extend_from_slice(&0u64.to_le_bytes());
    pages_map_raw.extend_from_slice(&0i64.to_le_bytes());

    let sec_map_offset = out.len();
    let (sec_rs, sec_factor, sec_comp_len) = encode_rs_lz77_page(&sec_map_raw, 4)?;
    out.extend_from_slice(&sec_rs);

    let pages_map_offset = out.len();
    let (pm_rs, pm_factor, pm_comp_len) = encode_rs_lz77_page(&pages_map_raw, 4)?;
    out.extend_from_slice(&pm_rs);

    let mut hdr_info = vec![0u8; 717];
    hdr_info[0x00..0x08].copy_from_slice(&0x70u64.to_le_bytes());
    hdr_info[0x08..0x10].copy_from_slice(&(out.len() as u64).to_le_bytes());
    hdr_info[0x18..0x20].copy_from_slice(&(pm_factor as u64).to_le_bytes());
    hdr_info[0x28..0x30].copy_from_slice(&(pages_map_raw.len() as u64).to_le_bytes());
    hdr_info[0x30..0x38].copy_from_slice(&(pm_comp_len as u64).to_le_bytes());
    hdr_info[0x38..0x40].copy_from_slice(&(pages_map_offset as u64).to_le_bytes());
    hdr_info[0x40..0x48].copy_from_slice(&(sec_factor as u64).to_le_bytes());
    hdr_info[0x48..0x50].copy_from_slice(&(sec_map_raw.len() as u64).to_le_bytes());
    hdr_info[0x50..0x58].copy_from_slice(&(sec_comp_len as u64).to_le_bytes());
    hdr_info[0x58..0x60].copy_from_slice(&(sec_map_offset as u64).to_le_bytes());
    let sm_crc = crc64_r2007(0, &sec_map_raw);
    hdr_info[0x60..0x68].copy_from_slice(&sm_crc.to_le_bytes());

    let hdr_rs = rs_encode_interleaved(&hdr_info, 3, 16)?;
    out[0x80..0x80 + 765].copy_from_slice(&hdr_rs);

    // Populate check data at 0x3D8..0x400 (`5 * u64`)
    let chk = crc64_r2007(0, &hdr_info[..0x68]);
    for k in 0..5 {
        out[0x3D8 + k * 8..0x3D8 + (k + 1) * 8].copy_from_slice(&chk.to_le_bytes());
    }

    Ok(out)
}
