//! `R2007` (`AC1021`) DWG container with Reed-Solomon `(255,239)`/`(255,251)` and LZ77 R21.

use crate::container::DwgContainer;
use crate::crc::crc64_r2007;
use crate::lz77_r21;
use crate::reed_solomon::{rs_decode_interleaved, rs_deinterleave_raw, rs_encode_interleaved};
use crate::security::{
    decrypt_section_data, encrypt_section_data, parse_security_section, serialize_security_section,
};
use crust_core::codepage::CodePage;
use crust_core::error::{CadError, Diagnostic, ReadMode, ReadOptions, Result};
use crust_core::version::CadVersion;
use std::collections::BTreeMap;

const R21_DATA_START: usize = 0x480;
const R21_HDR_METADATA_LEN: usize = 0x110;

/// Unpacks an R2007 (`AC1021`) DWG binary container with Reed-Solomon error correction.
pub fn unpack(data: &[u8], version: CadVersion, opts: &ReadOptions) -> Result<DwgContainer> {
    if data.len() < R21_DATA_START {
        return Err(CadError::InvalidFormat(
            "R2007 DWG smaller than 0x480 header".to_string(),
        ));
    }

    let maint = data[0x0B];
    let cp_raw = u16::from_le_bytes([data[0x13], data[0x14]]);
    let codepage = CodePage::from_dwg_id(cp_raw);
    let mut container = DwgContainer::new(version, codepage);
    container.maintenance_version = maint;

    // Decode 3-way interleaved RS (255, 239) file header block (`0x80..0x37D`, 765 bytes -> 717 info bytes)
    let hdr_info = decode_rs_with_fallback(
        &data[0x80..0x80 + 765],
        3,
        16,
        717,
        opts,
        "header",
        &mut container.diagnostics,
    )?;

    let compr_len = i32::from_le_bytes(hdr_info[0x18..0x1C].try_into().unwrap());
    let meta = if compr_len < 0 {
        let raw_len = (-compr_len) as usize;
        if 0x20 + raw_len > hdr_info.len() {
            return Err(CadError::CorruptData(
                "R2007 uncompressed header metadata exceeds block".to_string(),
            ));
        }
        let mut buf = vec![0u8; R21_HDR_METADATA_LEN];
        let take = raw_len.min(R21_HDR_METADATA_LEN);
        buf[..take].copy_from_slice(&hdr_info[0x20..0x20 + take]);
        buf
    } else if compr_len == 0 {
        vec![0u8; R21_HDR_METADATA_LEN]
    } else {
        let clen = compr_len as usize;
        if 0x20 + clen > hdr_info.len() {
            return Err(CadError::CorruptData(
                "R2007 compressed header metadata exceeds block".to_string(),
            ));
        }
        lz77_r21::decompress(&hdr_info[0x20..0x20 + clen], R21_HDR_METADATA_LEN)?
    };

    let read_u64 = |off: usize| -> u64 {
        u64::from_le_bytes(meta[off..off + 8].try_into().unwrap())
    };
    let pages_map_corr = read_u64(0x18) as usize;
    let pages_map_offset = read_u64(0x38) as usize;
    let pages_map_comp_sz = read_u64(0x50) as usize;
    let pages_map_decomp_sz = read_u64(0x58) as usize;

    let sec_map_comp_sz = read_u64(0xB0) as usize;
    let sec_map_id = read_u64(0xC0) as i64;
    let sec_map_decomp_sz = read_u64(0xC8) as usize;
    let sec_map_corr = read_u64(0xD8) as usize;

    // Decode PagesMap system page (RS (255, 239) + LZ77 R21)
    let pages_map_raw = decode_r21_sys_page(
        data,
        pages_map_offset,
        pages_map_comp_sz,
        pages_map_decomp_sz,
        pages_map_corr,
        opts,
        "PagesMap",
        &mut container.diagnostics,
    )?;

    // PagesMap offsets are sequential and relative to 0x480.
    let mut page_map: BTreeMap<i64, (usize, usize)> = BTreeMap::new();
    let mut cur_rel_off = 0usize;
    for chunk in pages_map_raw.chunks_exact(16) {
        let psize = i64::from_le_bytes(chunk[0..8].try_into().unwrap());
        let pid_raw = i64::from_le_bytes(chunk[8..16].try_into().unwrap());
        if psize <= 0 {
            break;
        }
        let pid = pid_raw.abs();
        let disk_sz = psize as usize;
        page_map.insert(pid, (cur_rel_off, disk_sz));
        cur_rel_off = cur_rel_off.saturating_add(disk_sz);
    }

    let Some(&(sec_map_rel_off, _)) = page_map.get(&sec_map_id) else {
        return Err(CadError::CorruptData(format!(
            "missing R2007 SectionsMap page {sec_map_id}"
        )));
    };

    // Decode SectionsMap system page (RS (255, 239) + LZ77 R21)
    let sec_map_raw = decode_r21_sys_page(
        data,
        sec_map_rel_off,
        sec_map_comp_sz,
        sec_map_decomp_sz,
        sec_map_corr,
        opts,
        "SectionsMap",
        &mut container.diagnostics,
    )?;

    struct RawSec {
        name: String,
        encrypted: bool,
        buf: Vec<u8>,
    }
    let mut parsed_secs = Vec::new();
    let mut sp = 0usize;

    // SectionsMap has NO leading section count; each entry is a 64-byte header + UTF-16 name + N*56B page descriptors.
    while sp + 64 <= sec_map_raw.len() {
        let data_size = u64::from_le_bytes(sec_map_raw[sp..sp + 8].try_into().unwrap()) as usize;
        let _max_size = u64::from_le_bytes(sec_map_raw[sp + 8..sp + 16].try_into().unwrap()) as usize;
        let encrypted = u64::from_le_bytes(sec_map_raw[sp + 16..sp + 24].try_into().unwrap());
        let _hash_code = u64::from_le_bytes(sec_map_raw[sp + 24..sp + 32].try_into().unwrap());
        let name_len = i64::from_le_bytes(sec_map_raw[sp + 32..sp + 40].try_into().unwrap());
        let _unknown = u64::from_le_bytes(sec_map_raw[sp + 40..sp + 48].try_into().unwrap());
        let encoding = u64::from_le_bytes(sec_map_raw[sp + 48..sp + 56].try_into().unwrap());
        let page_count = u64::from_le_bytes(sec_map_raw[sp + 56..sp + 64].try_into().unwrap()) as usize;
        sp += 64;

        let name_bytes_len = if name_len > 0 { name_len as usize } else { 0 };
        if sp + name_bytes_len > sec_map_raw.len() {
            return Err(CadError::CorruptData("truncated R2007 section name".to_string()));
        }
        let name = if name_bytes_len > 0 {
            let units: Vec<u16> = sec_map_raw[sp..sp + name_bytes_len]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|&u| u != 0)
                .collect();
            sp += name_bytes_len;
            String::from_utf16_lossy(&units)
        } else {
            String::new()
        };

        if data_size > opts.max_file_size {
            return Err(CadError::LimitExceeded(format!(
                "R2007 section '{name}' size {data_size} exceeds limit"
            )));
        }

        let mut out_buf = vec![0u8; data_size];
        for _ in 0..page_count {
            if sp + 56 > sec_map_raw.len() {
                if opts.mode == ReadMode::Strict {
                    return Err(CadError::CorruptData(format!(
                        "truncated page descriptor in R2007 section '{name}'"
                    )));
                }
                break;
            }
            let p_offset = u64::from_le_bytes(sec_map_raw[sp..sp + 8].try_into().unwrap()) as usize;
            let _p_size = i64::from_le_bytes(sec_map_raw[sp + 8..sp + 16].try_into().unwrap());
            let pid = i64::from_le_bytes(sec_map_raw[sp + 16..sp + 24].try_into().unwrap()).abs();
            let p_decomp = u64::from_le_bytes(sec_map_raw[sp + 24..sp + 32].try_into().unwrap()) as usize;
            let p_comp = u64::from_le_bytes(sec_map_raw[sp + 32..sp + 40].try_into().unwrap()) as usize;
            let _p_checksum = u64::from_le_bytes(sec_map_raw[sp + 40..sp + 48].try_into().unwrap());
            let _p_crc = u64::from_le_bytes(sec_map_raw[sp + 48..sp + 56].try_into().unwrap());
            sp += 56;

            if p_offset.saturating_add(p_decomp) > opts.max_file_size {
                return Err(CadError::LimitExceeded(format!(
                    "R2007 section '{name}' page extent exceeds limit"
                )));
            }
            if p_offset + p_decomp > out_buf.len() {
                out_buf.resize(p_offset + p_decomp, 0);
            }

            let Some(&(rel_off, _disk_sz)) = page_map.get(&pid) else {
                if opts.mode == ReadMode::Strict {
                    return Err(CadError::CorruptData(format!(
                        "missing R2007 page {pid} for section '{name}'"
                    )));
                }
                continue;
            };
            let file_off = R21_DATA_START + rel_off;

            let raw_payload = if encoding == 4 {
                let v1 = (p_comp + 7) & !7;
                let factor = v1.div_ceil(251).max(1);
                let rs_len = factor * 255;
                if file_off + rs_len > data.len() {
                    return Err(CadError::CorruptData(format!(
                        "R2007 section '{name}' page {pid} exceeds file bounds"
                    )));
                }
                decode_rs_with_fallback(
                    &data[file_off..file_off + rs_len],
                    factor,
                    4,
                    factor * 251,
                    opts,
                    &format!("'{name}' page {pid}"),
                    &mut container.diagnostics,
                )?
            } else {
                if file_off + p_comp > data.len() {
                    return Err(CadError::CorruptData(format!(
                        "R2007 section '{name}' raw page {pid} exceeds file bounds"
                    )));
                }
                data[file_off..file_off + p_comp].to_vec()
            };

            let comp_slice = &raw_payload[..p_comp.min(raw_payload.len())];
            let decoded = if p_comp != p_decomp {
                lz77_r21::decompress(comp_slice, p_decomp)?
            } else {
                comp_slice[..p_decomp.min(comp_slice.len())].to_vec()
            };
            let copy_n = decoded.len().min(out_buf.len().saturating_sub(p_offset));
            out_buf[p_offset..p_offset + copy_n].copy_from_slice(&decoded[..copy_n]);
        }

        if !name.is_empty() {
            parsed_secs.push(RawSec {
                name,
                encrypted: encrypted == 1,
                buf: out_buf,
            });
        }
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

fn decode_rs_with_fallback(
    encoded: &[u8],
    factor: usize,
    nroots: usize,
    expected_len: usize,
    opts: &ReadOptions,
    label: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Vec<u8>> {
    match rs_decode_interleaved(encoded, factor, nroots) {
        Ok((info, repairs)) => {
            if repairs > 0 {
                diagnostics.push(Diagnostic::info(
                    "DWG_R21_RS_REPAIR",
                    format!("Reed-Solomon repaired {repairs} corrupted bytes in R2007 {label}"),
                ));
            }
            Ok(info)
        }
        Err(err) => {
            if opts.mode == ReadMode::Strict {
                return Err(err);
            }
            diagnostics.push(Diagnostic::warning(
                "DWG_R21_RS_FALLBACK",
                format!("Reed-Solomon failed for R2007 {label} ({err}); using raw deinterleave"),
            ));
            let block_size = 255 - nroots;
            Ok(rs_deinterleave_raw(encoded, factor, block_size, expected_len))
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn decode_r21_sys_page(
    data: &[u8],
    rel_offset: usize,
    comp_sz: usize,
    decomp_sz: usize,
    corr_factor: usize,
    opts: &ReadOptions,
    label: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Vec<u8>> {
    let v1 = (comp_sz + 7) & !7;
    let total_size = v1.saturating_mul(corr_factor.max(1));
    let factor = total_size.div_ceil(239).max(1);
    let rs_len = factor * 255;
    let file_off = R21_DATA_START + rel_offset;
    if decomp_sz > opts.max_file_size || file_off + rs_len > data.len() {
        return Err(CadError::CorruptData(format!(
            "R2007 {label} page bounds invalid"
        )));
    }
    let info = decode_rs_with_fallback(
        &data[file_off..file_off + rs_len],
        factor,
        16,
        total_size,
        opts,
        label,
        diagnostics,
    )?;
    if comp_sz == decomp_sz {
        Ok(info[..decomp_sz.min(info.len())].to_vec())
    } else {
        lz77_r21::decompress(&info[..comp_sz.min(info.len())], decomp_sz)
    }
}

fn encode_rs_padded(payload: &[u8], nroots: usize) -> Result<Vec<u8>> {
    let aligned_len = (payload.len() + 7) & !7;
    let mut padded = vec![0u8; aligned_len];
    padded[..payload.len()].copy_from_slice(payload);
    let k = 255 - nroots;
    let factor = aligned_len.div_ceil(k).max(1);
    rs_encode_interleaved(&padded, factor, nroots)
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

    let mut out = vec![0u8; R21_DATA_START];
    out[0..6].copy_from_slice(container.version.as_code().as_bytes());
    out[0x0B] = container.maintenance_version;
    out[0x0C] = 0x03;
    out[0x11] = container.version.aux_header_version() as u8;
    out[0x12] = container.maintenance_version;
    out[0x13..0x15].copy_from_slice(&(container.codepage as u16).to_le_bytes());
    out[0x28..0x2C].copy_from_slice(&0x80u32.to_le_bytes());

    let mut pages_map_raw = Vec::new();
    let mut sec_map_raw = Vec::new();

    let mut next_pid = 1i64;
    let total_secs = sections_to_pack.len();
    for (sec_idx, (name, bytes, enc)) in sections_to_pack.iter().enumerate() {
        let chunks: Vec<&[u8]> = if bytes.is_empty() {
            vec![&[]]
        } else {
            bytes.chunks(MAX_PAGE_DECOMP).collect()
        };

        let utf16_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let name_byte_len = (utf16_name.len() * 2) as i64;
        let sec_id = (total_secs - sec_idx) as u64;

        // 64-byte section header in R2007 SectionsMap
        sec_map_raw.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        sec_map_raw.extend_from_slice(&(MAX_PAGE_DECOMP as u64).to_le_bytes());
        sec_map_raw.extend_from_slice(&enc.to_le_bytes());
        sec_map_raw.extend_from_slice(&0u64.to_le_bytes()); // hash_code
        sec_map_raw.extend_from_slice(&name_byte_len.to_le_bytes());
        sec_map_raw.extend_from_slice(&sec_id.to_le_bytes());
        sec_map_raw.extend_from_slice(&4u64.to_le_bytes()); // encoding = 4 (RS 255,251)
        sec_map_raw.extend_from_slice(&(chunks.len() as u64).to_le_bytes());
        for u in utf16_name {
            sec_map_raw.extend_from_slice(&u.to_le_bytes());
        }

        let mut p_off = 0u64;
        for chunk in chunks {
            let pid = next_pid;
            next_pid += 1;

            let comp = lz77_r21::compress(chunk);
            // Store compressed only if strictly smaller so p_comp == p_decomp unambiguously means raw.
            let payload: Vec<u8> = if !chunk.is_empty() && comp.len() < chunk.len() {
                comp
            } else {
                chunk.to_vec()
            };
            let rs_page = encode_rs_padded(&payload, 4)?;
            let rs_len = rs_page.len();
            out.extend_from_slice(&rs_page);

            pages_map_raw.extend_from_slice(&(rs_len as i64).to_le_bytes());
            pages_map_raw.extend_from_slice(&pid.to_le_bytes());

            let crc = crc64_r2007(0, chunk);
            // 56-byte local page descriptor
            sec_map_raw.extend_from_slice(&p_off.to_le_bytes());
            sec_map_raw.extend_from_slice(&(rs_len as i64).to_le_bytes());
            sec_map_raw.extend_from_slice(&pid.to_le_bytes());
            sec_map_raw.extend_from_slice(&(chunk.len() as u64).to_le_bytes());
            sec_map_raw.extend_from_slice(&(payload.len() as u64).to_le_bytes());
            sec_map_raw.extend_from_slice(&0u64.to_le_bytes()); // checksum
            sec_map_raw.extend_from_slice(&crc.to_le_bytes());

            p_off += chunk.len() as u64;
        }
    }

    let sec_map_id = next_pid;
    let sec_comp = lz77_r21::compress(&sec_map_raw);
    let sec_payload = if !sec_map_raw.is_empty() && sec_comp.len() < sec_map_raw.len() {
        sec_comp
    } else {
        sec_map_raw.clone()
    };
    let sec_rs = encode_rs_padded(&sec_payload, 16)?;
    out.extend_from_slice(&sec_rs);
    pages_map_raw.extend_from_slice(&(sec_rs.len() as i64).to_le_bytes());
    pages_map_raw.extend_from_slice(&sec_map_id.to_le_bytes());

    let pages_map_offset = out.len() - R21_DATA_START;
    let pm_comp = lz77_r21::compress(&pages_map_raw);
    let pm_payload = if !pages_map_raw.is_empty() && pm_comp.len() < pages_map_raw.len() {
        pm_comp
    } else {
        pages_map_raw.clone()
    };
    let pm_rs = encode_rs_padded(&pm_payload, 16)?;
    out.extend_from_slice(&pm_rs);

    let mut meta = vec![0u8; R21_HDR_METADATA_LEN];
    let write_u64 = |buf: &mut [u8], off: usize, val: u64| {
        buf[off..off + 8].copy_from_slice(&val.to_le_bytes());
    };
    write_u64(&mut meta, 0x00, 0x70);
    write_u64(&mut meta, 0x08, out.len() as u64);
    write_u64(&mut meta, 0x18, 1); // pages_map_correction_factor
    write_u64(&mut meta, 0x38, pages_map_offset as u64);
    write_u64(&mut meta, 0x50, pm_payload.len() as u64);
    write_u64(&mut meta, 0x58, pages_map_raw.len() as u64);
    write_u64(&mut meta, 0xA0, (total_secs + 1) as u64);
    write_u64(&mut meta, 0xB0, sec_payload.len() as u64);
    write_u64(&mut meta, 0xC0, sec_map_id as u64);
    write_u64(&mut meta, 0xC8, sec_map_raw.len() as u64);
    write_u64(&mut meta, 0xD8, 1); // sec_map_correction_factor
    write_u64(&mut meta, 0xE8, 0x60100);
    let hdr_crc64 = crc64_r2007(0, &meta[..0x108]);
    write_u64(&mut meta, 0x108, hdr_crc64);

    let meta_comp = lz77_r21::compress(&meta);
    let mut hdr_info = vec![0u8; 717];
    if meta_comp.len() <= hdr_info.len() - 0x20 {
        hdr_info[0x18..0x1C].copy_from_slice(&(meta_comp.len() as i32).to_le_bytes());
        hdr_info[0x20..0x20 + meta_comp.len()].copy_from_slice(&meta_comp);
    } else {
        let neg_len = -(meta.len() as i32);
        hdr_info[0x18..0x1C].copy_from_slice(&neg_len.to_le_bytes());
        hdr_info[0x20..0x20 + meta.len()].copy_from_slice(&meta);
    }

    let hdr_rs = rs_encode_interleaved(&hdr_info, 3, 16)?;
    out[0x80..0x80 + 765].copy_from_slice(&hdr_rs);

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r2007_pack_unpack_roundtrip_and_rs_recovery() {
        let mut container = DwgContainer::new(CadVersion::R2007, CodePage::Utf8);
        container
            .sections
            .insert("AcDb:Header".to_string(), vec![0x42; 512]);
        container
            .sections
            .insert("AcDb:AcDbObjects".to_string(), (0..4000u32).map(|i| ((i * 13) & 0xFF) as u8).collect());

        let mut packed = pack(&container, None).unwrap();
        // Inject 4 corrupted bytes in the R2007 header RS block (`0x80..0x37D`)
        packed[0x90] ^= 0xFF;
        packed[0x91] ^= 0x5A;
        packed[0x92] ^= 0xA5;
        packed[0x93] ^= 0x33;

        let unpacked = unpack(&packed, CadVersion::R2007, &ReadOptions::default()).unwrap();
        assert_eq!(unpacked.section("AcDb:Header").unwrap(), container.section("AcDb:Header").unwrap());
        assert_eq!(unpacked.section("AcDb:AcDbObjects").unwrap(), container.section("AcDb:AcDbObjects").unwrap());
        assert!(unpacked.diagnostics.iter().any(|d| d.code == "DWG_R21_RS_REPAIR"));
    }
}
