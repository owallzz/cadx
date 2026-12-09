//! GF(256) Reed-Solomon `(255, 251)` and `(255, 239)` interleaved codecs with Berlekamp-Massey recovery.

use crust_core::error::{CadError, Result};

/// Primitive polynomial `x^8 + x^4 + x^3 + x^2 + 1` (`0x11D`) used for `(255, 251)` data pages.
const GF_POLY_251: u16 = 0x11D;
/// Primitive polynomial `x^8 + x^6 + x^5 + x^3 + 1` (`0x169`) used for `(255, 239)` header and maps.
const GF_POLY_239: u16 = 0x169;

#[derive(Debug, Clone, Copy)]
struct GfTables {
    exp: [u8; 512],
    log: [u8; 256],
}

const GF_251: GfTables = build_gf_tables(GF_POLY_251);
const GF_239: GfTables = build_gf_tables(GF_POLY_239);

const fn build_gf_tables(poly: u16) -> GfTables {
    let mut exp = [0u8; 512];
    let mut log = [0u8; 256];
    let mut x = 1u16;
    let mut i = 0usize;
    while i < 255 {
        exp[i] = x as u8;
        exp[i + 255] = x as u8;
        log[x as usize] = i as u8;
        x <<= 1;
        if (x & 0x100) != 0 {
            x ^= poly;
        }
        i += 1;
    }
    GfTables { exp, log }
}

#[inline]
const fn tables_for_nroots(nroots: usize) -> &'static GfTables {
    if nroots == 16 {
        &GF_239
    } else {
        &GF_251
    }
}

#[inline]
fn gf_mul(gf: &GfTables, a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        0
    } else {
        let sum = usize::from(gf.log[usize::from(a)]) + usize::from(gf.log[usize::from(b)]);
        gf.exp[sum]
    }
}

#[inline]
fn gf_div(gf: &GfTables, a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        0
    } else {
        let diff = (255 + usize::from(gf.log[usize::from(a)]) - usize::from(gf.log[usize::from(b)])) % 255;
        gf.exp[diff]
    }
}

/// Generates systematic RS generator polynomial with `nroots` roots `alpha^1 ..= alpha^nroots`.
fn generator_poly(gf: &GfTables, nroots: usize) -> Vec<u8> {
    let mut gpoly = vec![1u8];
    for &root in &gf.exp[1..=nroots] {
        let mut next = vec![0u8; gpoly.len() + 1];
        for (i, &c) in gpoly.iter().enumerate() {
            next[i] ^= c;
            next[i + 1] ^= gf_mul(gf, c, root);
        }
        gpoly = next;
    }
    gpoly
}

/// Encodes one systematic R2007 RS codeword of total length `255` (`data_len = 255 - nroots`).
///
/// AutoCAD R2007 stores `data[0..k]` as ascending polynomial terms `x^{nroots}..x^{254}` and
/// `parity[0..nroots]` as ascending terms `x^0..x^{nroots-1}`.
pub fn rs_encode_block(data: &[u8], nroots: usize) -> Result<[u8; 255]> {
    let k = 255usize.saturating_sub(nroots);
    if data.len() > k {
        return Err(CadError::ReedSolomonError(format!(
            "RS payload length {} exceeds maximum data capacity {k}",
            data.len()
        )));
    }
    let gf = tables_for_nroots(nroots);
    let gpoly = generator_poly(gf, nroots);
    let mut codeword = [0u8; 255];
    codeword[..data.len()].copy_from_slice(data);

    let mut rem = vec![0u8; nroots];
    for i in (0..k).rev() {
        let feedback = codeword[i] ^ rem[0];
        rem.rotate_left(1);
        rem[nroots - 1] = 0;
        if feedback != 0 {
            for r in 0..nroots {
                rem[r] ^= gf_mul(gf, gpoly[r + 1], feedback);
            }
        }
    }
    for j in 0..nroots {
        codeword[k + j] = rem[nroots - 1 - j];
    }
    Ok(codeword)
}

/// Decodes and error-corrects a single 255-byte R2007 RS codeword (`nroots = 4` for (255,251), `16` for (255,239)).
/// Returns corrected `255 - nroots` info bytes and the count of repaired bytes.
pub fn rs_decode_block(block: &[u8; 255], nroots: usize) -> Result<(Vec<u8>, usize)> {
    let k = 255 - nroots;
    let gf = tables_for_nroots(nroots);

    // Map AutoCAD ascending-degree block into descending-degree Horner polynomial `poly[0]*x^254 + ... + poly[254]`.
    let mut poly = [0u8; 255];
    for i in 0..k {
        poly[i] = block[k - 1 - i];
    }
    for j in 0..nroots {
        poly[k + j] = block[254 - j];
    }

    // 1. Evaluate syndromes S_i = poly(alpha^{i+1}) for i = 0..nroots
    let mut syndromes = vec![0u8; nroots];
    let mut all_zero = true;
    for (i, s) in syndromes.iter_mut().enumerate() {
        let x = gf.exp[i + 1];
        let mut acc = 0u8;
        for &b in &poly {
            acc = gf_mul(gf, acc, x) ^ b;
        }
        *s = acc;
        if acc != 0 {
            all_zero = false;
        }
    }
    if all_zero {
        return Ok((block[..k].to_vec(), 0));
    }

    // 2. Berlekamp-Massey algorithm to find error locator polynomial lambda(x)
    let mut err_loc = vec![1u8];
    let mut old_loc = vec![1u8];
    for i in 0..nroots {
        let mut delta = syndromes[i];
        for j in 1..err_loc.len() {
            delta ^= gf_mul(gf, err_loc[j], syndromes[i - j]);
        }
        old_loc.insert(0, 0);
        if delta != 0 {
            if old_loc.len() > err_loc.len() {
                let new_loc: Vec<u8> = old_loc.iter().map(|&c| gf_mul(gf, c, delta)).collect();
                let inv_delta = gf_div(gf, 1, delta);
                old_loc = err_loc.iter().map(|&c| gf_mul(gf, c, inv_delta)).collect();
                err_loc = new_loc;
            }
            for j in 0..old_loc.len() {
                if j >= err_loc.len() {
                    err_loc.resize(j + 1, 0);
                }
                err_loc[j] ^= gf_mul(gf, delta, old_loc[j]);
            }
        }
    }
    while err_loc.last() == Some(&0) && err_loc.len() > 1 {
        err_loc.pop();
    }
    let num_errors = err_loc.len() - 1;
    if num_errors == 0 || num_errors * 2 > nroots {
        return Err(CadError::ReedSolomonError(format!(
            "uncorrectable Reed-Solomon errors ({num_errors} > {})",
            nroots / 2
        )));
    }

    // 3. Chien search for roots of lambda(alpha^{-deg}) -> positions in `poly[254 - deg]`
    let mut err_pos = Vec::with_capacity(num_errors);
    for pos in 0..255usize {
        let x_inv = gf.exp[255 - pos];
        let mut sum = 0u8;
        let mut x_pow = 1u8;
        for &c in &err_loc {
            sum ^= gf_mul(gf, c, x_pow);
            x_pow = gf_mul(gf, x_pow, x_inv);
        }
        if sum == 0 {
            err_pos.push(254 - pos);
        }
    }
    if err_pos.len() != num_errors {
        return Err(CadError::ReedSolomonError(
            "Chien search root count mismatch (too many errors)".to_string(),
        ));
    }

    // 4. Forney algorithm: compute error evaluator omega(x) = (S(x) * lambda(x)) mod x^nroots
    let mut omega = vec![0u8; nroots];
    for i in 0..nroots {
        let mut sum = 0u8;
        for j in 0..=i {
            if j < err_loc.len() {
                sum ^= gf_mul(gf, syndromes[i - j], err_loc[j]);
            }
        }
        omega[i] = sum;
    }

    let mut deriv = vec![0u8; err_loc.len().saturating_sub(1)];
    for i in (1..err_loc.len()).step_by(2) {
        deriv[i - 1] = err_loc[i];
    }

    for &poly_idx in &err_pos {
        let deg = 254 - poly_idx;
        let x_inv = gf.exp[255 - deg];
        let mut num = 0u8;
        let mut xp = 1u8;
        for &c in &omega {
            num ^= gf_mul(gf, c, xp);
            xp = gf_mul(gf, xp, x_inv);
        }
        let mut den = 0u8;
        let mut xp2 = 1u8;
        let x_inv2 = gf_mul(gf, x_inv, x_inv);
        for &c in deriv.iter().step_by(2) {
            den ^= gf_mul(gf, c, xp2);
            xp2 = gf_mul(gf, xp2, x_inv2);
        }
        if den == 0 {
            return Err(CadError::ReedSolomonError("zero Forney denominator".to_string()));
        }
        let mag = gf_div(gf, num, den);
        poly[poly_idx] ^= mag;
    }

    // Final syndrome check confirms zero residual errors
    for i in 0..nroots {
        let x = gf.exp[i + 1];
        let mut acc = 0u8;
        for &b in &poly {
            acc = gf_mul(gf, acc, x) ^ b;
        }
        if acc != 0 {
            return Err(CadError::ReedSolomonError(
                "Reed-Solomon verification failed after error correction".to_string(),
            ));
        }
    }

    let mut out = vec![0u8; k];
    for i in 0..k {
        out[i] = poly[k - 1 - i];
    }
    Ok((out, err_pos.len()))
}

/// Encodes `raw_info` using `factor`-way interleaved RS codewords `(255, 255 - nroots)`
/// (block-major logical order -> byte-interleaved disk order).
pub fn rs_encode_interleaved(raw_info: &[u8], factor: usize, nroots: usize) -> Result<Vec<u8>> {
    let k = 255 - nroots;
    let mut out = vec![0u8; factor * 255];
    for block_idx in 0..factor {
        let mut block_data = vec![0u8; k];
        let start = block_idx * k;
        if start < raw_info.len() {
            let take = (raw_info.len() - start).min(k);
            block_data[..take].copy_from_slice(&raw_info[start..start + take]);
        }
        let cw = rs_encode_block(&block_data, nroots)?;
        for (j, &b) in cw.iter().enumerate() {
            out[j * factor + block_idx] = b;
        }
    }
    Ok(out)
}

/// Decodes and error-corrects a `factor`-way interleaved RS buffer of length `factor * 255`,
/// returning sequential block-major info bytes (`factor * k`) and total repaired byte count.
pub fn rs_decode_interleaved(
    encoded: &[u8],
    factor: usize,
    nroots: usize,
) -> Result<(Vec<u8>, usize)> {
    if encoded.len() < factor * 255 {
        return Err(CadError::ReedSolomonError(format!(
            "interleaved RS buffer length {} < expected {}",
            encoded.len(),
            factor * 255
        )));
    }
    let k = 255 - nroots;
    let mut out = vec![0u8; factor * k];
    let mut total_repaired = 0usize;

    for block_idx in 0..factor {
        let mut cw = [0u8; 255];
        for j in 0..255 {
            cw[j] = encoded[j * factor + block_idx];
        }
        let (decoded, repaired) = rs_decode_block(&cw, nroots)?;
        total_repaired += repaired;
        out[block_idx * k..(block_idx + 1) * k].copy_from_slice(&decoded[..k]);
    }
    Ok((out, total_repaired))
}

/// Raw deinterleave without RS error correction (lenient fallback when a generator omits/corrupts parity).
pub fn rs_deinterleave_raw(encoded: &[u8], factor: usize, block_size: usize, out_len: usize) -> Vec<u8> {
    let mut out = vec![0u8; out_len];
    let mut idx = 0usize;
    let mut rem = out_len;
    for block_idx in 0..factor {
        if rem == 0 {
            break;
        }
        let sz = rem.min(block_size);
        rem -= sz;
        let mut ci = block_idx;
        let end = idx + sz;
        while idx < end && ci < encoded.len() {
            out[idx] = encoded[ci];
            idx += 1;
            ci += factor;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rs_255_251_recovers_two_byte_errors() {
        let data: Vec<u8> = (0..251).map(|i| ((i * 37) ^ 0x5A) as u8).collect();
        let mut cw = rs_encode_block(&data, 4).unwrap();
        cw[17] ^= 0xFF;
        cw[210] ^= 0x42;
        let (recovered, fixes) = rs_decode_block(&cw, 4).unwrap();
        assert_eq!(fixes, 2);
        assert_eq!(recovered, data);
    }

    #[test]
    fn rs_255_239_interleaved_recovers_burst_corruption() {
        let data: Vec<u8> = (0..717).map(|i| ((i * 19 + 3) & 0xFF) as u8).collect();
        let mut enc = rs_encode_interleaved(&data, 3, 16).unwrap();
        // Corrupt 18 consecutive interleaved bytes (6 bytes per codeword <= 8 max!)
        for slot in &mut enc[100..118] {
            *slot ^= 0xA5;
        }
        let (dec, fixes) = rs_decode_interleaved(&enc, 3, 16).unwrap();
        assert_eq!(fixes, 18);
        assert_eq!(dec, data);
    }
}
