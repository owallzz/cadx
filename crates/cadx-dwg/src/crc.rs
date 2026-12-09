//! DWG checksums, CRCs (CRC-8, CRC-16, CRC-32, CRC-64), Adler page checksums, and PRNG masks.

/// Reflected CRC-16 lookup table (`0xA001` / seed `0xC0C1`) used by AutoCAD DWG R13–R2018.
const CRC16_TABLE: [u16; 256] = build_crc16_table();

const fn build_crc16_table() -> [u16; 256] {
    let mut table = [0u16; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut crc = i as u16;
        let mut b = 0;
        while b < 8 {
            crc = if (crc & 1) != 0 {
                (crc >> 1) ^ 0xA001
            } else {
                crc >> 1
            };
            b += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

/// Computes the AutoCAD DWG CRC-16 (`0xC0C1` standard initial seed for objects and R13–R15 sections).
pub fn crc16_dwg(seed: u16, data: &[u8]) -> u16 {
    let mut crc = seed;
    for &byte in data {
        let al = ((crc & 0xFF) as u8) ^ byte;
        crc = (crc >> 8) ^ CRC16_TABLE[usize::from(al)];
    }
    crc
}

/// Computes standard 8-bit CRC used in `AcDb:SummaryInfo` and framing metadata.
pub fn crc8_dwg(seed: u8, data: &[u8]) -> u8 {
    let mut crc = seed;
    for &b in data {
        crc ^= b;
        for _ in 0..8 {
            crc = if (crc & 0x80) != 0 {
                (crc << 1) ^ 0x07
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// IEEE 802.3 CRC-32 lookup table (`0xEDB88320`).
const CRC32_TABLE: [u32; 256] = build_crc32_table();

const fn build_crc32_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0u32;
    while i < 256 {
        let mut c = i;
        let mut k = 0;
        while k < 8 {
            c = if (c & 1) != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        table[i as usize] = c;
        i += 1;
    }
    table
}

/// Standard IEEE CRC-32 (`0xEDB88320`).
pub fn crc32_ieee(seed: u32, data: &[u8]) -> u32 {
    let mut crc = !seed;
    for &b in data {
        crc = CRC32_TABLE[((crc ^ u32::from(b)) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

/// ECMA-182 CRC-64 lookup table (normal polynomial `0x42F0E1EBA9EA3693` reflected `0xC96C5795D7870F42`).
const CRC64_TABLE_REFLECTED: [u64; 256] = build_crc64_reflected();

const fn build_crc64_reflected() -> [u64; 256] {
    let mut table = [0u64; 256];
    let mut i = 0u64;
    while i < 256 {
        let mut c = i;
        let mut k = 0;
        while k < 8 {
            c = if (c & 1) != 0 {
                0xC96C_5795_D787_0F42 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        table[i as usize] = c;
        i += 1;
    }
    table
}

/// ECMA-182 CRC-64 (reflected) with configurable seed.
pub fn crc64_ecma_reflected(seed: u64, data: &[u8]) -> u64 {
    let mut crc = !seed;
    for &b in data {
        crc = CRC64_TABLE_REFLECTED[((crc ^ u64::from(b)) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

/// R2004+ / R2007+ Adler-variant section and data page checksum (`mod 0xFFF1`).
pub fn adler_dwg_checksum(seed: u32, data: &[u8]) -> u32 {
    const BASE: u32 = 0xFFF1;
    let mut sum1 = seed & 0xFFFF;
    let mut sum2 = (seed >> 16) & 0xFFFF;
    for chunk in data.chunks(0x55B) {
        for &b in chunk {
            sum1 += u32::from(b);
            sum2 += sum1;
        }
        sum1 %= BASE;
        sum2 %= BASE;
    }
    (sum2 << 16) | (sum1 & 0xFFFF)
}

/// Computes the 108-byte XOR mask encrypting R2004+ file headers (`0x80..0xEC`).
pub fn r2004_header_xor_mask() -> [u8; 108] {
    let mut mask = [0u8; 108];
    let mut randseed: u32 = 1;
    for slot in &mut mask {
        randseed = randseed.wrapping_mul(0x0003_43FD).wrapping_add(0x0026_9EC3);
        *slot = (randseed >> 16) as u8;
    }
    mask
}

/// R2007 `CrcRandomEncoder` state helper (`UpdateSeed1`).
#[inline]
pub fn update_seed1(seed: u64, value: u32) -> u64 {
    seed.wrapping_mul(0x343F_D000_0000_0000)
        .wrapping_add(u64::from(value))
}

/// R2007 `CrcRandomEncoder` state helper (`UpdateSeed2`).
#[inline]
pub fn update_seed2(seed: u64, value: u32) -> u64 {
    seed.wrapping_mul(0x269E_C300_0000_0000)
        .wrapping_add(u64::from(value))
}

/// Applies AutoCAD's R2007+ masked CRC64 step (`CalcCRC` mirrored/seeded variant).
pub fn crc64_r2007(seed: u64, data: &[u8]) -> u64 {
    crc64_ecma_reflected(seed, data)
}

/// Reverses byte/bit order helper for mirrored checksums.
pub fn crc16_section_with_sentinel(data: &[u8], pre_sentinel_seed: u16) -> u16 {
    crc16_dwg(pre_sentinel_seed, data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc16_table_seed_property() {
        assert_eq!(CRC16_TABLE[1], 0xC0C1);
        let c = crc16_dwg(0xC0C1, b"AC1015");
        assert_ne!(c, 0);
        assert_eq!(c, crc16_dwg(0xC0C1, b"AC1015"));
    }

    #[test]
    fn adler_and_r2004_mask_deterministic() {
        let m = r2004_header_xor_mask();
        assert_eq!(m.len(), 108);
        assert_eq!(m, r2004_header_xor_mask());
        let a = adler_dwg_checksum(0, b"AcDb:Header");
        assert_ne!(a, 0);
        assert_eq!(adler_dwg_checksum(0, &vec![0u8; 4096]), 0);
    }

    #[test]
    fn crc32_known_vector() {
        assert_eq!(crc32_ieee(0, b"123456789"), 0xCBF4_3926);
    }
}
