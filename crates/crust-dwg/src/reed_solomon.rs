//! GF(256) Reed-Solomon `(255, 251)` and `(255, 239)` interleaved codecs with Berlekamp-Massey recovery.

use crust_core::error::{CadError, Result};

/// Primitive polynomial `x^8 + x^4 + x^3 + x^2 + 1` (`0x11D`) used in DWG RS codes.
const GF_POLY: u16 = 0x11D;

#[derive(Debug, Clone, Copy)]
struct GfTables {
    exp: [u8; 512],
    log: [u8; 256],
}

const GF: GfTables = build_gf_tables();

const fn build_gf_tables() -> GfTables {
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
            x ^= GF_POLY;
        }
        i += 1;
    }
    GfTables { exp, log }
}

#[inline]
fn gf_mul(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        0
    } else {
        let sum = usize::from(GF.log[usize::from(a)]) + usize::from(GF.log[usize::from(b)]);
        GF.exp[sum]
    }
}

#[inline]
fn gf_div(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        0
    } else {
        let diff = (255 + usize::from(GF.log[usize::from(a)]) - usize::from(GF.log[usize::from(b)])) % 255;
        GF.exp[diff]
    }
}

/// Generates systematic RS generator polynomial with `nroots` roots `alpha^1 ..= alpha^nroots`.
fn generator_poly(nroots: usize) -> Vec<u8> {
    let mut gpoly = vec![1u8];
    for &root in &GF.exp[1..=nroots] {
        let mut next = vec![0u8; gpoly.len() + 1];
        for (i, &c) in gpoly.iter().enumerate() {
            next[i] ^= c;
            next[i + 1] ^= gf_mul(c, root);
        }
        gpoly = next;
    }
    gpoly
}

/// Encodes one systematic RS codeword of total length `255` (`data_len = 255 - nroots`).
/// Data occupies bytes `0..data_len`, followed by `nroots` parity bytes.
pub fn rs_encode_block(data: &[u8], nroots: usize) -> Result<[u8; 255]> {
    let k = 255usize.saturating_sub(nroots);
    if data.len() > k {
        return Err(CadError::ReedSolomonError(format!(
            "RS payload length {} exceeds maximum data capacity {k}",
            data.len()
        )));
    }
    let gpoly = generator_poly(nroots);
    let mut codeword = [0u8; 255];
    codeword[..data.len()].copy_from_slice(data);

    // Polynomial division x^nroots * message(x) mod gen(x)
    let mut rem = vec![0u8; nroots];
    for &msg_byte in &codeword[..k] {
        let feedback = msg_byte ^ rem[0];
        rem.rotate_left(1);
        rem[nroots - 1] = 0;
        if feedback != 0 {
            for i in 0..nroots {
                rem[i] ^= gf_mul(gpoly[i + 1], feedback);
            }
        }
    }
    codeword[k..255].copy_from_slice(&rem);
    Ok(codeword)
}

/// Decodes and error-corrects a single 255-byte RS codeword (`nroots = 4` for (255,251), `16` for (255,239)).
/// Returns corrected `255 - nroots` info bytes and the count of repaired bytes.
pub fn rs_decode_block(block: &[u8; 255], nroots: usize) -> Result<(Vec<u8>, usize)> {
    let k = 255 - nroots;
    let mut cw = *block;

    // 1. Evaluate syndromes S_i = cw(alpha^{i+1}) for i = 0..nroots
    let mut syndromes = vec![0u8; nroots];
    let mut all_zero = true;
    for (i, s) in syndromes.iter_mut().enumerate() {
        let x = GF.exp[i + 1];
        let mut acc = 0u8;
        for &b in &cw {
            acc = gf_mul(acc, x) ^ b;
        }
        *s = acc;
        if acc != 0 {
            all_zero = false;
        }
    }
    if all_zero {
        return Ok((cw[..k].to_vec(), 0));
    }

    // 2. Berlekamp-Massey algorithm to find error locator polynomial lambda(x)
    let mut err_loc = vec![1u8];
    let mut old_loc = vec![1u8];
    for i in 0..nroots {
        let mut delta = syndromes[i];
        for j in 1..err_loc.len() {
            delta ^= gf_mul(err_loc[j], syndromes[i - j]);
        }
        old_loc.insert(0, 0);
        if delta != 0 {
            if old_loc.len() > err_loc.len() {
                let new_loc: Vec<u8> = old_loc.iter().map(|&c| gf_mul(c, delta)).collect();
                let inv_delta = gf_div(1, delta);
                old_loc = err_loc.iter().map(|&c| gf_mul(c, inv_delta)).collect();
                err_loc = new_loc;
            }
            for j in 0..old_loc.len() {
                if j >= err_loc.len() {
                    err_loc.resize(j + 1, 0);
                }
                err_loc[j] ^= gf_mul(delta, old_loc[j]);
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

    // 3. Chien search for roots of lambda(alpha^{-i}) -> error positions (power of x in codeword[254 - pos])
    let mut err_pos = Vec::with_capacity(num_errors);
    for pos in 0..255usize {
        let x_inv = GF.exp[255 - pos];
        let mut sum = 0u8;
        let mut x_pow = 1u8;
        for &c in &err_loc {
            sum ^= gf_mul(c, x_pow);
            x_pow = gf_mul(x_pow, x_inv);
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
                sum ^= gf_mul(syndromes[i - j], err_loc[j]);
            }
        }
        omega[i] = sum;
    }

    // Formal derivative lambda'(x)
    let mut deriv = vec![0u8; err_loc.len().saturating_sub(1)];
    for i in (1..err_loc.len()).step_by(2) {
        deriv[i - 1] = err_loc[i];
    }

    for &byte_idx in &err_pos {
        let deg = 254 - byte_idx;
        let x_inv = GF.exp[255 - deg];
        let mut num = 0u8;
        let mut xp = 1u8;
        for &c in &omega {
            num ^= gf_mul(c, xp);
            xp = gf_mul(xp, x_inv);
        }
        let mut den = 0u8;
        let mut xp2 = 1u8;
        let x_inv2 = gf_mul(x_inv, x_inv);
        for &c in deriv.iter().step_by(2) {
            den ^= gf_mul(c, xp2);
            xp2 = gf_mul(xp2, x_inv2);
        }
        if den == 0 {
            return Err(CadError::ReedSolomonError("zero Forney denominator".to_string()));
        }
        // Notice first consecutive root = 1 -> multiply by x_inv? Standard Forney for fcr=1: - omega(X^-1) / lambda'(X^-1)
        let mag = gf_div(num, den);
        cw[byte_idx] ^= mag;
    }

    // Final syndrome check confirms zero residual errors
    for i in 0..nroots {
        let x = GF.exp[i + 1];
        let mut acc = 0u8;
        for &b in &cw {
            acc = gf_mul(acc, x) ^ b;
        }
        if acc != 0 {
            return Err(CadError::ReedSolomonError(
                "Reed-Solomon verification failed after error correction".to_string(),
            ));
        }
    }

    Ok((cw[..k].to_vec(), err_pos.len()))
}

/// Encodes `raw_info` using `factor`-way interleaved RS codewords `(255, 255 - nroots)`.
pub fn rs_encode_interleaved(raw_info: &[u8], factor: usize, nroots: usize) -> Result<Vec<u8>> {
    let k = 255 - nroots;
    let total_info = factor * k;
    let mut out = vec![0u8; factor * 255];
    for block_idx in 0..factor {
        let mut block_data = vec![0u8; k];
        for (j, slot) in block_data.iter_mut().enumerate().take(k) {
            let flat_i = j * factor + block_idx;
            if flat_i < raw_info.len() && flat_i < total_info {
                *slot = raw_info[flat_i];
            }
        }
        let cw = rs_encode_block(&block_data, nroots)?;
        for (j, &b) in cw.iter().enumerate() {
            out[j * factor + block_idx] = b;
        }
    }
    Ok(out)
}

/// Decodes and error-corrects a `factor`-way interleaved RS buffer of length `factor * 255`.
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
        for (j, &b) in decoded.iter().enumerate() {
            out[j * factor + block_idx] = b;
        }
    }
    Ok((out, total_repaired))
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
