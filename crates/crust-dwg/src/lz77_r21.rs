//! R2007 (`AC1021`) DWG LZ77 compression and decompression.

use crust_core::error::{CadError, Result};

/// Reconstructs R21 literal permutation in chunks of 32 bytes plus exact 1..=31 tail blocks.
fn copy_literals_r21(src: &[u8], mut s_idx: usize, dst: &mut [u8], mut d_idx: usize, mut len: usize) -> Result<()> {
    if s_idx + len > src.len() || d_idx + len > dst.len() {
        return Err(CadError::DecompressionError(
            "R21 literal copy out of bounds".to_string(),
        ));
    }
    while len >= 32 {
        copy4b(src, s_idx + 24, dst, d_idx);
        copy4b(src, s_idx + 28, dst, d_idx + 4);
        copy4b(src, s_idx + 16, dst, d_idx + 8);
        copy4b(src, s_idx + 20, dst, d_idx + 12);
        copy4b(src, s_idx + 8, dst, d_idx + 16);
        copy4b(src, s_idx + 12, dst, d_idx + 20);
        copy4b(src, s_idx, dst, d_idx + 24);
        copy4b(src, s_idx + 4, dst, d_idx + 28);
        s_idx += 32;
        d_idx += 32;
        len -= 32;
    }
    match len {
        0 => {}
        1 => copy1b(src, s_idx, dst, d_idx),
        2 => copy2b(src, s_idx, dst, d_idx),
        3 => copy3b(src, s_idx, dst, d_idx),
        4 => copy4b(src, s_idx, dst, d_idx),
        5 => {
            copy1b(src, s_idx + 4, dst, d_idx);
            copy4b(src, s_idx, dst, d_idx + 1);
        }
        6 => {
            copy1b(src, s_idx + 5, dst, d_idx);
            copy4b(src, s_idx + 1, dst, d_idx + 1);
            copy1b(src, s_idx, dst, d_idx + 5);
        }
        7 => {
            copy2b(src, s_idx + 5, dst, d_idx);
            copy4b(src, s_idx + 1, dst, d_idx + 2);
            copy1b(src, s_idx, dst, d_idx + 6);
        }
        8 => copy8b(src, s_idx, dst, d_idx),
        9 => {
            copy1b(src, s_idx + 8, dst, d_idx);
            copy8b(src, s_idx, dst, d_idx + 1);
        }
        10 => {
            copy1b(src, s_idx + 9, dst, d_idx);
            copy8b(src, s_idx + 1, dst, d_idx + 1);
            copy1b(src, s_idx, dst, d_idx + 9);
        }
        11 => {
            copy2b(src, s_idx + 9, dst, d_idx);
            copy8b(src, s_idx + 1, dst, d_idx + 2);
            copy1b(src, s_idx, dst, d_idx + 10);
        }
        12 => {
            copy4b(src, s_idx + 8, dst, d_idx);
            copy8b(src, s_idx, dst, d_idx + 4);
        }
        13 => {
            copy1b(src, s_idx + 12, dst, d_idx);
            copy4b(src, s_idx + 8, dst, d_idx + 1);
            copy8b(src, s_idx, dst, d_idx + 5);
        }
        14 => {
            copy1b(src, s_idx + 13, dst, d_idx);
            copy4b(src, s_idx + 9, dst, d_idx + 1);
            copy8b(src, s_idx + 1, dst, d_idx + 5);
            copy1b(src, s_idx, dst, d_idx + 13);
        }
        15 => {
            copy2b(src, s_idx + 13, dst, d_idx);
            copy4b(src, s_idx + 9, dst, d_idx + 2);
            copy8b(src, s_idx + 1, dst, d_idx + 6);
            copy1b(src, s_idx, dst, d_idx + 14);
        }
        16 => copy16b(src, s_idx, dst, d_idx),
        17 => {
            copy8b(src, s_idx + 9, dst, d_idx);
            copy1b(src, s_idx + 8, dst, d_idx + 8);
            copy8b(src, s_idx, dst, d_idx + 9);
        }
        18 => {
            copy1b(src, s_idx + 17, dst, d_idx);
            copy16b(src, s_idx + 1, dst, d_idx + 1);
            copy1b(src, s_idx, dst, d_idx + 17);
        }
        19 => {
            copy3b(src, s_idx + 16, dst, d_idx);
            copy16b(src, s_idx, dst, d_idx + 3);
        }
        20 => {
            copy4b(src, s_idx + 16, dst, d_idx);
            copy8b(src, s_idx + 8, dst, d_idx + 4);
            copy8b(src, s_idx, dst, d_idx + 12);
        }
        21 => {
            copy1b(src, s_idx + 20, dst, d_idx);
            copy4b(src, s_idx + 16, dst, d_idx + 1);
            copy8b(src, s_idx + 8, dst, d_idx + 5);
            copy8b(src, s_idx, dst, d_idx + 13);
        }
        22 => {
            copy2b(src, s_idx + 20, dst, d_idx);
            copy4b(src, s_idx + 16, dst, d_idx + 2);
            copy8b(src, s_idx + 8, dst, d_idx + 6);
            copy8b(src, s_idx, dst, d_idx + 14);
        }
        23 => {
            copy3b(src, s_idx + 20, dst, d_idx);
            copy4b(src, s_idx + 16, dst, d_idx + 3);
            copy8b(src, s_idx + 8, dst, d_idx + 7);
            copy8b(src, s_idx, dst, d_idx + 15);
        }
        24 => {
            copy8b(src, s_idx + 16, dst, d_idx);
            copy16b(src, s_idx, dst, d_idx + 8);
        }
        25 => {
            copy8b(src, s_idx + 17, dst, d_idx);
            copy1b(src, s_idx + 16, dst, d_idx + 8);
            copy16b(src, s_idx, dst, d_idx + 9);
        }
        26 => {
            copy1b(src, s_idx + 25, dst, d_idx);
            copy8b(src, s_idx + 17, dst, d_idx + 1);
            copy1b(src, s_idx + 16, dst, d_idx + 9);
            copy16b(src, s_idx, dst, d_idx + 10);
        }
        27 => {
            copy2b(src, s_idx + 25, dst, d_idx);
            copy8b(src, s_idx + 17, dst, d_idx + 2);
            copy1b(src, s_idx + 16, dst, d_idx + 10);
            copy16b(src, s_idx, dst, d_idx + 11);
        }
        28 => {
            copy4b(src, s_idx + 24, dst, d_idx);
            copy8b(src, s_idx + 16, dst, d_idx + 4);
            copy8b(src, s_idx + 8, dst, d_idx + 12);
            copy8b(src, s_idx, dst, d_idx + 20);
        }
        29 => {
            copy1b(src, s_idx + 28, dst, d_idx);
            copy4b(src, s_idx + 24, dst, d_idx + 1);
            copy8b(src, s_idx + 16, dst, d_idx + 5);
            copy8b(src, s_idx + 8, dst, d_idx + 13);
            copy8b(src, s_idx, dst, d_idx + 21);
        }
        30 => {
            copy2b(src, s_idx + 28, dst, d_idx);
            copy4b(src, s_idx + 24, dst, d_idx + 2);
            copy8b(src, s_idx + 16, dst, d_idx + 6);
            copy8b(src, s_idx + 8, dst, d_idx + 14);
            copy8b(src, s_idx, dst, d_idx + 22);
        }
        31 => {
            copy1b(src, s_idx + 30, dst, d_idx);
            copy4b(src, s_idx + 26, dst, d_idx + 1);
            copy8b(src, s_idx + 18, dst, d_idx + 5);
            copy8b(src, s_idx + 10, dst, d_idx + 13);
            copy8b(src, s_idx + 2, dst, d_idx + 21);
            copy2b(src, s_idx, dst, d_idx + 29);
        }
        _ => unreachable!(),
    }
    Ok(())
}

#[inline]
fn copy1b(src: &[u8], si: usize, dst: &mut [u8], di: usize) {
    dst[di] = src[si];
}
#[inline]
fn copy2b(src: &[u8], si: usize, dst: &mut [u8], di: usize) {
    dst[di] = src[si + 1];
    dst[di + 1] = src[si];
}
#[inline]
fn copy3b(src: &[u8], si: usize, dst: &mut [u8], di: usize) {
    dst[di] = src[si + 2];
    dst[di + 1] = src[si + 1];
    dst[di + 2] = src[si];
}
#[inline]
fn copy4b(src: &[u8], si: usize, dst: &mut [u8], di: usize) {
    dst[di..di + 4].copy_from_slice(&src[si..si + 4]);
}
#[inline]
fn copy8b(src: &[u8], si: usize, dst: &mut [u8], di: usize) {
    copy4b(src, si, dst, di);
    copy4b(src, si + 4, dst, di + 4);
}
#[inline]
fn copy16b(src: &[u8], si: usize, dst: &mut [u8], di: usize) {
    copy8b(src, si + 8, dst, di);
    copy8b(src, si, dst, di + 8);
}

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

    let mut dst = vec![0u8; expected_size];
    let mut si = 0usize;
    let mut di = 0usize;
    let end = src.len();

    let mut op = src[si];
    si += 1;
    let mut length = 0usize;

    if si >= end {
        return Err(CadError::DecompressionError(
            "truncated R21 LZ77 stream".to_string(),
        ));
    }

    if (op & 0xF0) == 0x20 {
        if si + 3 > end {
            return Err(CadError::DecompressionError(
                "truncated R21 0x20 header".to_string(),
            ));
        }
        si += 3;
        length = usize::from(src[si - 1] & 0x07);
    }

    let read_u8 = |idx: &mut usize| -> Result<u8> {
        if *idx >= end {
            return Err(CadError::DecompressionError(
                "unexpected end of R21 LZ77 stream".to_string(),
            ));
        }
        let b = src[*idx];
        *idx += 1;
        Ok(b)
    };

    let read_literal_length = |cur_op: u8, idx: &mut usize| -> Result<usize> {
        let mut len = usize::from(cur_op) + 8;
        if len == 0x17 {
            let mut n = usize::from(read_u8(idx)?);
            len += n;
            if n == 0xFF {
                loop {
                    let lo = usize::from(read_u8(idx)?);
                    let hi = usize::from(read_u8(idx)?);
                    n = lo | (hi << 8);
                    len = len.saturating_add(n);
                    if n != 0xFFFF {
                        break;
                    }
                    if len > expected_size + 4096 {
                        return Err(CadError::DecompressionError(
                            "runaway literal length in R21 LZ77 stream".to_string(),
                        ));
                    }
                }
            }
        }
        Ok(len)
    };

    let read_instructions = |cur_op: &mut u8, len: &mut usize, soff: &mut usize, idx: &mut usize| -> Result<()> {
        match *cur_op >> 4 {
            0 => {
                *len = usize::from(*cur_op & 0x0F) + 0x13;
                let lo = usize::from(read_u8(idx)?);
                *cur_op = read_u8(idx)?;
                *len += usize::from((*cur_op >> 3) & 0x10);
                *soff = ((usize::from(*cur_op & 0x78)) << 5) + 1 + lo;
            }
            1 => {
                *len = usize::from(*cur_op & 0x0F) + 3;
                let lo = usize::from(read_u8(idx)?);
                *cur_op = read_u8(idx)?;
                *soff = ((usize::from(*cur_op & 0xF8)) << 5) + 1 + lo;
            }
            2 => {
                let b0 = usize::from(read_u8(idx)?);
                let b1 = usize::from(read_u8(idx)?);
                *soff = b0 | ((b1 << 8) & 0xFF00);
                *len = usize::from(*cur_op & 0x07);
                if (*cur_op & 0x08) == 0 {
                    *cur_op = read_u8(idx)?;
                    *len += usize::from(*cur_op & 0xF8);
                } else {
                    *soff += 1;
                    let b2 = usize::from(read_u8(idx)?);
                    *len += b2 << 3;
                    *cur_op = read_u8(idx)?;
                    *len += (usize::from(*cur_op & 0xF8) << 8) + 0x100;
                }
            }
            _ => {
                *len = usize::from(*cur_op >> 4);
                let lo = usize::from(*cur_op & 0x0F);
                *cur_op = read_u8(idx)?;
                *soff = ((usize::from(*cur_op & 0xF8)) << 1) + lo + 1;
            }
        }
        Ok(())
    };

    while si < end {
        if length == 0 {
            length = read_literal_length(op, &mut si)?;
        }
        copy_literals_r21(src, si, &mut dst, di, length)?;
        si += length;
        di += length;

        if si >= end {
            break;
        }

        let mut soff = 0usize;
        op = read_u8(&mut si)?;
        read_instructions(&mut op, &mut length, &mut soff, &mut si)?;

        loop {
            if soff == 0 || soff > di {
                return Err(CadError::DecompressionError(format!(
                    "invalid R21 back-reference offset {soff} at output pos {di}"
                )));
            }
            if di + length > dst.len() {
                return Err(CadError::DecompressionError(
                    "R21 LZ77 match output exceeds expected size".to_string(),
                ));
            }
            for _ in 0..length {
                let b = dst[di - soff];
                dst[di] = b;
                di += 1;
            }
            length = usize::from(op & 0x07);
            if length != 0 || si >= end {
                break;
            }
            op = read_u8(&mut si)?;
            if (op >> 4) == 0 {
                break;
            }
            if (op >> 4) == 15 {
                op &= 0x0F;
            }
            read_instructions(&mut op, &mut length, &mut soff, &mut si)?;
        }
    }

    if di < expected_size {
        return Err(CadError::DecompressionError(format!(
            "R21 LZ77 decoded {di} bytes, expected {expected_size}"
        )));
    }
    Ok(dst)
}

struct R21Encoder {
    out: Vec<u8>,
    is_first: bool,
    pending: u8,
}

impl R21Encoder {
    fn new(cap: usize) -> Self {
        Self {
            out: Vec::with_capacity(cap),
            is_first: true,
            pending: 0,
        }
    }

    fn write_byte(&mut self, v: u8) {
        if self.is_first {
            self.is_first = false;
        } else {
            self.out.push(self.pending);
        }
        self.pending = v;
    }

    fn flush(mut self) -> Vec<u8> {
        if !self.is_first {
            self.out.push(self.pending);
        }
        self.out
    }

    fn write_literal_length(&mut self, literal_count: usize) {
        if literal_count <= 7 {
            if self.out.is_empty() && self.is_first {
                self.write_byte(32);
                self.write_byte(0);
                self.write_byte(0);
                self.write_byte(0);
            }
            self.pending |= literal_count as u8;
        } else if literal_count <= 22 {
            self.write_byte((literal_count - 8) as u8);
        } else if literal_count < 278 {
            self.write_byte(15);
            self.write_byte((literal_count - 23) as u8);
        } else {
            self.write_byte(15);
            self.write_byte(0xFF);
            let mut rem = literal_count - 255 - 23;
            while rem >= 65535 {
                self.write_byte(0xFF);
                self.write_byte(0xFF);
                rem -= 65535;
            }
            self.write_byte((rem & 0xFF) as u8);
            self.write_byte(((rem >> 8) & 0xFF) as u8);
        }
    }

    fn write_literals(&mut self, src: &[u8], mut pos: usize, mut count: usize) {
        while count >= 32 {
            self.w4(src, pos + 24);
            self.w4(src, pos + 28);
            self.w4(src, pos + 16);
            self.w4(src, pos + 20);
            self.w4(src, pos + 8);
            self.w4(src, pos + 12);
            self.w4(src, pos);
            self.w4(src, pos + 4);
            pos += 32;
            count -= 32;
        }
        if count > 0 {
            let mut id = [0u8; 31];
            for (i, slot) in id[..count].iter_mut().enumerate() {
                *slot = i as u8;
            }
            let mut map = [0u8; 31];
            copy_literals_r21(&id[..count], 0, &mut map[..count], 0, count)
                .expect("valid R21 tail length 1..=31");
            let mut block = [0u8; 31];
            for d in 0..count {
                block[usize::from(map[d])] = src[pos + d];
            }
            for &b in &block[..count] {
                self.write_byte(b);
            }
        }
    }

    fn w4(&mut self, s: &[u8], p: usize) { for i in 0..4 { self.write_byte(s[p + i]); } }

    fn write_match(&mut self, offset: usize, length: usize, literal_count: usize) {
        if (length < 15 || (length == 15 && literal_count != 0)) && offset < 513 {
            self.write_byte(((length << 4) | ((offset - 1) & 0xF)) as u8);
            self.write_byte((((offset - 1) >> 1) & 0xF8) as u8);
        } else if length <= 18 && offset < 8193 {
            self.write_byte((((length - 3) & 0xF) | 0x10) as u8);
            self.write_byte(((offset - 1) & 0xFF) as u8);
            self.write_byte((((offset - 1) >> 5) & 0xF8) as u8);
        } else if length <= 50 && offset < 4097 {
            if literal_count == 0 {
                self.write_byte((((length - 3) & 0xF) | 0xF0) as u8);
            } else {
                self.write_byte(((length - 3) & 0xF) as u8);
            }
            self.write_byte(((offset - 1) & 0xFF) as u8);
            self.write_byte(((((length + 13) << 3) & 0x80) | (((offset - 1) >> 5) & 0x78)) as u8);
        } else if length <= 255 {
            self.write_byte(((length & 7) | 0x20) as u8);
            self.write_byte((offset & 0xFF) as u8);
            self.write_byte(((offset >> 8) & 0xFF) as u8);
            self.write_byte((length & 0xF8) as u8);
        } else {
            self.write_byte(((length & 7) | 0x28) as u8);
            self.write_byte(((offset - 1) & 0xFF) as u8);
            self.write_byte((((offset - 1) >> 8) & 0xFF) as u8);
            self.write_byte(((length - 256) >> 3) as u8);
            self.write_byte((((length - 256) >> 8) & 0xF8) as u8);
        }
    }
}

/// Compresses `src` using R2007 (`AC1021`) LZ77 framing.
pub fn compress(src: &[u8]) -> Vec<u8> {
    if src.is_empty() {
        return Vec::new();
    }
    let n = src.len();
    let mut enc = R21Encoder::new(n / 2 + 16);
    if n < 4 {
        enc.write_literal_length(n);
        enc.write_literals(src, 0, n);
        return enc.flush();
    }

    let mut hash_table = vec![-1isize; 65536];
    let hash_at = |p: usize| -> usize {
        (((usize::from(src[p + 2])) << 8) ^ (usize::from(src[p + 1]) << 4) ^ usize::from(src[p]))
            & 0xFFFF
    };
    hash_table[hash_at(0)] = 0;

    let mut pos = 1usize;
    let mut literal_count = 1usize;

    while pos + 3 <= n {
        let h = hash_at(pos);
        let prev = hash_table[h];
        hash_table[h] = pos as isize;

        let mut best_len = 0usize;
        let mut best_off = 0usize;

        if prev >= 0 {
            let p_idx = prev as usize;
            let dist = pos - p_idx;
            if dist > 0 && dist <= 0xFFFF {
                let max_mlen = (n - pos).min(0x7FF + 256);
                let mut ml = 0usize;
                while ml < max_mlen && src[p_idx + ml] == src[pos + ml] {
                    ml += 1;
                }
                if ml >= 3 && (ml > 15 || dist < 8193) {
                    if ml <= 255 && ml > 50 && !(dist < 4097) {
                        // In `0x20` mode (`(op & 8) == 0`), offset has NO +1 so dist == 0..=65535 and must hold `>= 8`
                        best_len = ml;
                        best_off = dist;
                    } else if ml > 15 || ml >= 3 {
                        best_len = ml;
                        best_off = dist;
                    }
                }
            }
        }

        // Only emit if encodable by one of R21's match forms cleanly
        let encodable = best_len >= 3
            && (((best_len < 15 || (best_len == 15 && literal_count != 0)) && best_off < 513)
                || (best_len <= 18 && best_off < 8193)
                || (best_len <= 50
                    && best_off < 4097
                    && (best_len >= 19 || best_len <= 15)
                    && (best_len <= 18 || (19..=34).contains(&best_len)))
                || ((19..=255).contains(&best_len) && best_len & 0xF8 != 0)
                || best_len >= 256);

        if encodable {
            if literal_count > 0 {
                enc.write_literal_length(literal_count);
                enc.write_literals(src, pos - literal_count, literal_count);
            }
            enc.write_match(best_off, best_len, literal_count);
            pos += best_len;
            literal_count = 0;
        } else {
            pos += 1;
            literal_count += 1;
        }
    }

    literal_count += n - pos;
    if literal_count > 0 {
        enc.write_literal_length(literal_count);
        enc.write_literals(src, n - literal_count, literal_count);
    }

    enc.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r21_lz77_roundtrip_all_small_and_large_lengths() {
        for len in 0usize..=40 {
            let sample: Vec<u8> = (0..len).map(|i| ((i * 73 + 11) & 0xFF) as u8).collect();
            let c = compress(&sample);
            let d = decompress(&c, sample.len()).unwrap();
            assert_eq!(d, sample, "failed for len={len}");
        }

        let mut payload = Vec::new();
        for i in 0..300u16 {
            payload.extend_from_slice(b"R2007_LZ77_DATA_BLOCK_");
            payload.extend_from_slice(&i.to_le_bytes());
        }
        for sample in [
            b"BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB".as_slice(),
            &payload[..],
        ] {
            let c = compress(sample);
            let d = decompress(&c, sample.len()).unwrap();
            assert_eq!(d, sample);
        }
    }
}
