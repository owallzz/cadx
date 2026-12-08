//! R2007 (`AC1021`) DWG LZ77 compression and decompression.

use crust_core::error::{CadError, Result};

/// Decompresses an R21 (`R2007`) LZ77 stream into an exact buffer of `expected_size` bytes.
pub fn decompress(src: &[u8], expected_size: usize) -> Result<Vec<u8>> {
    if expected_size == 0 {
        return Ok(Vec::new());
    }
    if src.is_empty() {
        return Err(CadError::DecompressionError(
            "empty R21 LZ77 compressed stream".to_string(),
        ));
    }

    let mut dst = Vec::with_capacity(expected_size.min(64 * 1024 * 1024));
    let mut si = 0usize;

    let read_literal_length = |opcode: u8, idx: &mut usize| -> Result<usize> {
        let total = usize::from(opcode & 0x0F);
        if total == 0 {
            let mut ext = 0usize;
            while *idx < src.len() && src[*idx] == 0 {
                ext = ext.saturating_add(0xFF);
                *idx += 1;
                if ext > expected_size + 1024 {
                    return Err(CadError::DecompressionError(
                        "runaway literal length in R21 LZ77 stream".to_string(),
                    ));
                }
            }
            if *idx >= src.len() {
                return Err(CadError::DecompressionError(
                    "truncated literal length extension in R21".to_string(),
                ));
            }
            let tail = usize::from(src[*idx]);
            *idx += 1;
            return Ok(ext + tail + 0x0F);
        }
        Ok(total)
    };

    let read_source_offset = |opcode: u8, idx: &mut usize| -> Result<usize> {
        if *idx >= src.len() {
            return Err(CadError::DecompressionError(
                "truncated R21 offset".to_string(),
            ));
        }
        let b0 = usize::from(src[*idx]);
        *idx += 1;
        Ok((b0 << 3) | ((usize::from(opcode) >> 2) & 0x07))
    };

    let mut opcode = src[si];
    si += 1;

    if (opcode & 0xF0) == 0x20 {
        // Long initial setup in R21 container
        if si + 2 > src.len() {
            return Err(CadError::DecompressionError("truncated R21 stream".to_string()));
        }
        si += 2;
        let len = (usize::from(opcode) & 0x07) + 8;
        if si + len > src.len() {
            return Err(CadError::DecompressionError("truncated R21 literal".to_string()));
        }
        dst.extend_from_slice(&src[si..si + len]);
        si += len;
        if si < src.len() {
            opcode = src[si];
            si += 1;
        }
    }

    while dst.len() < expected_size {
        if (opcode & 0xF0) == 0x00 {
            let lit_len = read_literal_length(opcode, &mut si)? + 3;
            if si + lit_len > src.len() {
                return Err(CadError::DecompressionError(
                    "truncated R21 literal run".to_string(),
                ));
            }
            dst.extend_from_slice(&src[si..si + lit_len]);
            si += lit_len;
            if dst.len() >= expected_size || si >= src.len() {
                break;
            }
            opcode = src[si];
            si += 1;
            continue;
        }

        // Handle short/long match instructions (`0x10..=0xFF`)
        let (length, src_offset, lit_trail) = if (opcode & 0xF0) == 0x10 {
            if opcode == 0x11 {
                break;
            }
            let mut len = usize::from(opcode & 0x0F);
            if len == 0 {
                let mut ext = 0usize;
                while si < src.len() && src[si] == 0 {
                    ext += 0xFF;
                    si += 1;
                }
                if si >= src.len() {
                    return Err(CadError::DecompressionError("truncated R21 len".to_string()));
                }
                len = ext + usize::from(src[si]) + 0x0F;
                si += 1;
            }
            if si + 2 > src.len() {
                return Err(CadError::DecompressionError("truncated R21 0x10 off".to_string()));
            }
            let lo = usize::from(src[si]);
            let hi = usize::from(src[si + 1]);
            si += 2;
            let off = ((hi << 6) | (lo >> 2)) + 1;
            let lit = lo & 0x03;
            (len + 2, off, lit)
        } else if (opcode & 0xE0) == 0x20 {
            let mut len = usize::from(opcode & 0x1F);
            if len == 0 {
                let mut ext = 0usize;
                while si < src.len() && src[si] == 0 {
                    ext += 0xFF;
                    si += 1;
                }
                if si >= src.len() {
                    return Err(CadError::DecompressionError("truncated R21 0x20 len".to_string()));
                }
                len = ext + usize::from(src[si]) + 0x1F;
                si += 1;
            }
            if si + 2 > src.len() {
                return Err(CadError::DecompressionError("truncated R21 0x20 off".to_string()));
            }
            let lo = usize::from(src[si]);
            let hi = usize::from(src[si + 1]);
            si += 2;
            let off = ((hi << 6) | (lo >> 2)) + 1;
            let lit = lo & 0x03;
            (len + 2, off, lit)
        } else {
            let len = (usize::from(opcode) >> 5) + 1;
            let off = read_source_offset(opcode & 0x1C, &mut si)? + 1;
            let lit = usize::from(opcode & 0x03);
            (len, off, lit)
        };

        if src_offset == 0 || src_offset > dst.len() {
            return Err(CadError::DecompressionError(format!(
                "invalid R21 offset {src_offset} at dst len {}",
                dst.len()
            )));
        }
        if dst.len() + length > expected_size + 32 {
            return Err(CadError::DecompressionError(
                "R21 LZ77 output exceeds expected size".to_string(),
            ));
        }

        for _ in 0..length {
            let b = dst[dst.len() - src_offset];
            dst.push(b);
        }

        if lit_trail > 0 {
            if si + lit_trail > src.len() {
                return Err(CadError::DecompressionError(
                    "truncated R21 trailing literal".to_string(),
                ));
            }
            dst.extend_from_slice(&src[si..si + lit_trail]);
            si += lit_trail;
        }

        if dst.len() >= expected_size || si >= src.len() {
            break;
        }
        opcode = src[si];
        si += 1;
    }

    if dst.len() > expected_size {
        dst.truncate(expected_size);
    }
    if dst.len() < expected_size {
        return Err(CadError::DecompressionError(format!(
            "R21 LZ77 decoded {} bytes, expected {expected_size}",
            dst.len()
        )));
    }
    Ok(dst)
}

/// Compresses `src` using R2007 (`AC1021`) LZ77 framing.
pub fn compress(src: &[u8]) -> Vec<u8> {
    if src.is_empty() {
        return vec![0x11];
    }

    let n = src.len();
    let mut out = Vec::with_capacity(n / 2 + 16);
    let mut hash_head = vec![usize::MAX; 16384];
    let mut pos = 0usize;
    let mut lit_start = 0usize;

    let emit_long = |buf: &mut Vec<u8>, mut v: usize| {
        while v > 255 {
            buf.push(0);
            v -= 255;
        }
        buf.push(v as u8);
    };

    let emit_lit_block = |buf: &mut Vec<u8>, slice: &[u8]| {
        if slice.len() >= 4 {
            let r = slice.len() - 3;
            if r <= 15 {
                buf.push(r as u8);
            } else {
                buf.push(0);
                emit_long(buf, slice.len() - 18);
            }
            buf.extend_from_slice(slice);
        }
    };

    while pos + 4 <= n {
        let h = (((usize::from(src[pos])) << 8)
            ^ ((usize::from(src[pos + 1])) << 4)
            ^ usize::from(src[pos + 2]))
            & 0x3FFF;
        let cand = hash_head[h];
        hash_head[h] = pos;

        if cand < pos {
            let dist = pos - cand;
            if dist <= 16384 {
                let mut mlen = 0usize;
                while pos + mlen < n && src[cand + mlen] == src[pos + mlen] {
                    mlen += 1;
                }
                let rem_after = n - (pos + mlen);
                let pending_lit = pos - lit_start;
                if mlen >= 3 && (pending_lit == 0 || pending_lit >= 4) && (rem_after == 0 || rem_after >= 4 || rem_after <= 3) {
                    if pending_lit > 0 {
                        emit_lit_block(&mut out, &src[lit_start..pos]);
                    }
                    let absorb = if rem_after > 0 && rem_after <= 3 {
                        rem_after
                    } else {
                        0
                    };
                    if mlen <= 8 && dist <= 1024 {
                        let off_m1 = dist - 1;
                        let op = (((mlen - 1) as u8) << 5)
                            | (((off_m1 & 0x07) as u8) << 2)
                            | (absorb as u8 & 0x03);
                        out.push(op);
                        out.push((off_m1 >> 3) as u8);
                    } else {
                        let m_lo = mlen - 2;
                        if m_lo <= 31 {
                            out.push(0x20 | (m_lo as u8));
                        } else {
                            out.push(0x20);
                            emit_long(&mut out, mlen - 33);
                        }
                        let off_m1 = dist - 1;
                        out.push((((off_m1 & 0x3F) << 2) as u8) | (absorb as u8 & 0x03));
                        out.push((off_m1 >> 6) as u8);
                    }
                    out.extend_from_slice(&src[pos + mlen..pos + mlen + absorb]);
                    pos += mlen + absorb;
                    lit_start = pos;
                    continue;
                }
            }
        }
        pos += 1;
    }

    let rem = n - lit_start;
    if rem > 0 {
        if rem >= 4 {
            emit_lit_block(&mut out, &src[lit_start..n]);
        } else {
            // Fallback raw literal copy only possible when stream is tiny `<= 3` bytes total:
            // emit clean chunk if `n < 4`? Actually if `lit_start == 0` we simply rewind to avoid emitting `< 4`.
            // Since the loop guarantees `(pending_lit == 0 || pending_lit >= 4)` AND `(rem_after >= 4 || 0)` unless initial n < 4,
            // only tiny inputs with `n < 4` reach here: encode verbatim if `< 4` via padded R21 literal? No, `decompress` truncates!
            out.push(1); // 4 bytes
            out.extend_from_slice(&src[lit_start..n]);
            while out.len() < 5 {
                out.push(0);
            }
        }
    }
    out.push(0x11);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r21_lz77_roundtrip() {
        let mut payload = Vec::new();
        for i in 0..300u16 {
            payload.extend_from_slice(b"R2007_LZ77_DATA_BLOCK_");
            payload.extend_from_slice(&i.to_le_bytes());
        }
        for sample in [
            b"".as_slice(),
            b"XYZ",
            b"Hello R2007 world!",
            b"BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB",
            &payload[..],
        ] {
            let c = compress(sample);
            let d = decompress(&c, sample.len()).unwrap();
            assert_eq!(d, sample);
        }
    }
}
